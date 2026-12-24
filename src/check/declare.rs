//! What every file declares, resolved across files: its structs and the signatures of its procs.

#[cfg(test)]
mod fuzz;

use std::{
    collections::{HashMap, HashSet},
    mem,
};

use super::{
    Error, Result,
    ir::{
        CType, Enum, EnumId, EnumVariant, Lines, Mode, Struct, StructField, StructId, Type, Types,
    },
};
use crate::ast::{self, Kind, Modifier, Position, Visibility};

#[derive(Debug)]
pub(super) struct ParamSig {
    pub(super) ty: Type,
    pub(super) mode: Mode,
}

#[derive(Debug)]
pub(super) struct Signature {
    pub(super) kind: Kind,
    pub(super) visibility: Visibility,
    pub(super) params: Box<[ParamSig]>,
    pub(super) returns: Option<Type>,
    pub(super) position: Position,
}

#[derive(Debug, Default)]
struct ModuleDecls {
    procs: HashMap<Box<str>, Signature>,
    structs: HashMap<Box<str>, StructId>,
    enums: HashMap<Box<str>, EnumId>,
}

/// The declarations of every file of the program.
///
/// Invariants, after [`declare`] succeeds: a [`StructId`] is an index into `structs` and an
/// [`EnumId`] one into `enums`, every id in `modules` names a type of that module and of that
/// name, every field and variant datum of struct or enum type holds a valid id, and a struct or
/// enum that has `Copy` is pure data: it holds only numbers and types that have `Copy`, and no
/// pointer.
#[derive(Debug, Default)]
pub(crate) struct Declarations {
    structs: Vec<Struct>,
    enums: Vec<Enum>,
    modules: HashMap<Box<str>, ModuleDecls>,
}

fn at(module: usize) -> impl FnOnce(Error) -> Error {
    move |error| Error::InFile(module, Box::new(error))
}

/// Every file of the program, in the order the driver loaded them, with its name.
pub(crate) type Files<'a> = [(&'a str, &'a ast::Module)];

pub(crate) fn declare(files: &Files<'_>) -> Result<Declarations> {
    let mut declarations = Declarations::default();
    for (index, (name, module)) in files.iter().enumerate() {
        declarations
            .register_structs(name, module)
            .map_err(at(index))?;
    }
    for (index, (name, module)) in files.iter().enumerate() {
        declarations
            .register_enums(name, module)
            .map_err(at(index))?;
    }
    for (index, (name, module)) in files.iter().enumerate() {
        declarations
            .resolve_fields(name, module)
            .map_err(at(index))?;
    }
    for (index, (name, module)) in files.iter().enumerate() {
        declarations
            .resolve_variants(name, module)
            .map_err(at(index))?;
    }
    for (index, (name, module)) in files.iter().enumerate() {
        declarations.check_cycles(name, module).map_err(at(index))?;
    }
    for (index, (name, module)) in files.iter().enumerate() {
        declarations
            .verify_frozen_fields(name, module)
            .map_err(at(index))?;
    }
    for (index, (name, module)) in files.iter().enumerate() {
        declarations
            .grant_abilities(name, module)
            .map_err(at(index))?;
    }
    for (index, (name, module)) in files.iter().enumerate() {
        declarations
            .verify_abilities(name, module)
            .map_err(at(index))?;
    }
    for (index, (name, module)) in files.iter().enumerate() {
        declarations
            .declare_procs(name, module)
            .map_err(at(index))?;
    }
    declarations.check_invariants();
    Ok(declarations)
}

impl Declarations {
    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        for (module, found) in &self.modules {
            for (name, id) in &found.structs {
                let definition = &self.structs[id.0];
                assert!(
                    definition.module == *module && definition.name == *name,
                    "a module maps a struct name to the struct of that name in that module"
                );
            }
        }
        for (index, definition) in self.structs.iter().enumerate() {
            assert!(
                !definition.copy || self.pointer_in(Type::Struct(StructId(index))).is_none(),
                "a struct that has Copy is pure data, so it holds no pointer"
            );
            self.check_all_held(Type::Struct(StructId(index)), definition.copy);
        }
        for (index, definition) in self.enums.iter().enumerate() {
            assert!(
                !definition.copy || self.pointer_in(Type::Enum(EnumId(index))).is_none(),
                "an enum that has Copy is pure data, so it holds no pointer"
            );
            self.check_all_held(Type::Enum(EnumId(index)), definition.copy);
        }
    }

    fn check_all_held(&self, holder: Type, holder_copies: bool) {
        for held in self.held_types(holder) {
            self.check_held(held, holder_copies);
        }
    }

    /// A held type names a declared type, and one that has `Copy` for what has `Copy`.
    fn check_held(&self, ty: Type, holder_copies: bool) {
        let declared = match ty.thaw() {
            Type::Struct(inner) => inner.0 < self.structs.len(),
            Type::Enum(inner) => inner.0 < self.enums.len(),
            _ => true,
        };
        assert!(declared, "a held struct or enum is a declared one");
        assert!(
            !holder_copies || self.has_copy(ty.thaw()).unwrap_or(true),
            "pure data that has Copy only holds data that has it"
        );
    }

    pub(crate) fn structs(&self) -> &[Struct] {
        &self.structs
    }

    pub(crate) fn types(&self) -> Types<'_> {
        Types {
            structs: &self.structs,
            enums: &self.enums,
        }
    }

    pub(crate) fn enums(&self) -> &[Enum] {
        &self.enums
    }

    pub(super) fn enum_def(&self, id: EnumId) -> &Enum {
        &self.enums[id.0]
    }

    /// Whether a struct or an enum has `Copy`, and `None` for any other type.
    pub(super) fn has_copy(&self, ty: Type) -> Option<bool> {
        match ty {
            Type::Struct(id) => Some(self.struct_def(id).copy),
            Type::Enum(id) => Some(self.enum_def(id).copy),
            _ => None,
        }
    }

    pub(super) fn struct_def(&self, id: StructId) -> &Struct {
        &self.structs[id.0]
    }

    /// How a type is written in an error message.
    pub(crate) fn name_of(&self, ty: Type) -> String {
        match ty {
            Type::Struct(id) => self.struct_def(id).name.to_string(),
            Type::Enum(id) => self.enum_def(id).name.to_string(),
            Type::CType(ty) => format!("c::{}", ty.name()),
            Type::Ptr(None) => "*c::void".to_owned(),
            Type::Ptr(Some(ty)) => format!("*c::{}", ty.name()),
            Type::Frozen(_) => format!("#{}", self.name_of(ty.thaw())),
            primitive => primitive.name().to_owned(),
        }
    }

    pub(super) fn proc_signature(&self, module: &str, name: &str) -> Option<&Signature> {
        self.modules.get(module)?.procs.get(name)
    }

    /// Checks that `module` can be the file a program starts in.
    pub(crate) fn check_entry(&self, module: &str) -> Result<()> {
        let main = self.proc_signature(module, "main").ok_or(Error::NoMain)?;
        if main.kind == Kind::Func {
            return Err(Error::MainNotProc(main.position));
        }
        if !main.params.is_empty() || !matches!(main.returns, None | Some(Type::I32)) {
            return Err(Error::MainSignature(main.position));
        }
        Ok(())
    }

    fn register_structs(&mut self, module: &str, ast: &ast::Module) -> Result<()> {
        self.modules.entry(module.into()).or_default();
        for item in &ast.structs {
            if !item.name.starts_with(|c: char| c.is_ascii_uppercase()) {
                return Err(Error::StructName(item.position, item.name.clone()));
            }
            let id = StructId(self.structs.len());
            let known = self
                .modules
                .get_mut(module)
                .expect("the module was added above")
                .structs
                .insert(item.name.clone(), id);
            if known.is_some() {
                return Err(Error::DuplicateStruct(item.position, item.name.clone()));
            }
            self.structs.push(Struct {
                module: module.into(),
                name: item.name.clone(),
                visibility: item.visibility,
                open: item.open,
                fields: Box::default(),
                copy: false,
                lines: Lines {
                    first: item.position.line,
                    last: item.end_line,
                },
            });
        }
        Ok(())
    }

    fn register_enums(&mut self, module: &str, ast: &ast::Module) -> Result<()> {
        for item in &ast.enums {
            if !item.name.starts_with(|c: char| c.is_ascii_uppercase()) {
                return Err(Error::EnumName(item.position, item.name.clone()));
            }
            let id = EnumId(self.enums.len());
            let found = self
                .modules
                .get_mut(module)
                .expect("the module was added when its structs were registered");
            if found.structs.contains_key(&item.name)
                || found.enums.insert(item.name.clone(), id).is_some()
            {
                return Err(Error::DuplicateEnum(item.position, item.name.clone()));
            }
            self.enums.push(Enum {
                module: module.into(),
                name: item.name.clone(),
                visibility: item.visibility,
                variants: Box::default(),
                copy: false,
                lines: Lines {
                    first: item.position.line,
                    last: item.end_line,
                },
            });
        }
        Ok(())
    }

    fn struct_id(&self, module: &str, name: &str) -> Option<StructId> {
        self.modules.get(module)?.structs.get(name).copied()
    }

    fn enum_id(&self, module: &str, name: &str) -> Option<EnumId> {
        self.modules.get(module)?.enums.get(name).copied()
    }

    /// The struct or enum called `name` in the file `module`.
    fn user_type(&self, module: &str, name: &str) -> Option<Type> {
        self.struct_id(module, name)
            .map(Type::Struct)
            .or_else(|| self.enum_id(module, name).map(Type::Enum))
    }

    /// The enum a written path names, as seen from the file `module`: the enum of that file, or
    /// one of a file it imports, which has to be `pub`.
    pub(super) fn resolve_enum(
        &self,
        module: &str,
        imports: &[ast::Import],
        path: &ast::VariantPath,
        position: Position,
    ) -> Result<EnumId> {
        let from = path.module.as_deref().unwrap_or(module);
        if from != module && !imports.iter().any(|import| &*import.name == from) {
            return Err(Error::NotImported(position, from.into()));
        }
        let id = self
            .enum_id(from, &path.enum_name)
            .ok_or_else(|| Error::UnknownType(position, path.enum_name.clone()))?;
        if self.enum_def(id).visibility == Visibility::Private && from != module {
            return Err(Error::PrivateType(position, path.enum_name.clone()));
        }
        Ok(id)
    }

    /// The type a written type name stands for, as seen from the file `module`.
    pub(super) fn resolve_type(
        &self,
        module: &str,
        imports: &[ast::Import],
        name: &ast::TypeName,
    ) -> Result<Type> {
        if name.module.as_deref() == Some("c") {
            return Self::resolve_c_type(name);
        }
        if name.pointer {
            return Err(Error::PointerNeedsC(name.position));
        }
        let Some(from) = &name.module else {
            if let Some(primitive) = Type::from_name(&name.name) {
                return Ok(primitive);
            }
            return self
                .user_type(module, &name.name)
                .ok_or_else(|| Error::UnknownType(name.position, name.name.clone()));
        };
        if &**from != module && !imports.iter().any(|import| import.name == *from) {
            return Err(Error::NotImported(name.position, from.clone()));
        }
        let found = self
            .user_type(from, &name.name)
            .ok_or_else(|| Error::UnknownType(name.position, name.name.clone()))?;
        if self.is_private_type(found) && &**from != module {
            return Err(Error::PrivateType(name.position, name.name.clone()));
        }
        Ok(found)
    }

    /// A type of the `c` namespace, or a pointer to one.
    fn resolve_c_type(name: &ast::TypeName) -> Result<Type> {
        let position = name.position;
        let written = &*name.name;
        match (written, name.pointer) {
            ("void", true) => Ok(Type::Ptr(None)),
            ("void", false) => Err(Error::VoidNeedsPointer(position)),
            ("int" | "long" | "short" | "unsigned" | "signed", _) => {
                Err(Error::SizedByTarget(position, name.name.clone()))
            }
            (_, pointer) => {
                let found = CType::from_name(written)
                    .ok_or_else(|| Error::UnknownCType(position, name.name.clone()))?;
                Ok(if pointer {
                    Type::Ptr(Some(found))
                } else {
                    Type::CType(found)
                })
            }
        }
    }

    fn resolve_fields(&mut self, module: &str, ast: &ast::Module) -> Result<()> {
        for item in &ast.structs {
            let mut fields: Vec<StructField> = Vec::with_capacity(item.fields.len());
            for field in &item.fields {
                let found = self.resolve_field(module, ast, item, field, &fields)?;
                fields.push(found);
            }
            if fields.is_empty() {
                return Err(Error::EmptyStruct(item.position, item.name.clone()));
            }
            let id = self
                .struct_id(module, &item.name)
                .expect("every struct was registered");
            self.structs[id.0].fields = fields.into_iter().collect();
        }
        Ok(())
    }

    fn resolve_field(
        &self,
        module: &str,
        ast: &ast::Module,
        item: &ast::Struct,
        field: &ast::Field,
        before: &[StructField],
    ) -> Result<StructField> {
        let mutable = match field.ty.modifier {
            Modifier::Bare | Modifier::Frozen => false,
            Modifier::Own { mutable } => mutable,
            Modifier::Borrow { .. } => return Err(Error::StoredBorrow(field.position)),
        };
        if before.iter().any(|other| other.name == field.name) {
            let name = item.name.clone();
            return Err(Error::DuplicateField(
                field.position,
                name,
                field.name.clone(),
            ));
        }
        let mut ty = self.resolve_type(module, &ast.imports, &field.ty)?;
        let shows_private =
            item.visibility == Visibility::Public && item.open && self.is_private_type(ty);
        if shows_private {
            return Err(Error::PrivateTypeInPublic {
                position: field.position,
                name: item.name.clone(),
                ty: self.name_of(ty).into(),
            });
        }
        if field.ty.modifier == Modifier::Frozen {
            // whether it is pure data waits until every struct has its fields
            ty = ty
                .freeze()
                .ok_or_else(|| self.not_pure(ty, field.ty.position))?;
        }
        Ok(StructField {
            name: field.name.clone(),
            ty,
            mutable,
        })
    }

    fn is_private_type(&self, ty: Type) -> bool {
        match ty {
            Type::Struct(id) => self.struct_def(id).visibility == Visibility::Private,
            Type::Enum(id) => self.enum_def(id).visibility == Visibility::Private,
            _ => false,
        }
    }

    /// Rejects a struct or an enum that holds itself, directly or through other types.
    fn check_cycles(&self, module: &str, ast: &ast::Module) -> Result<()> {
        for item in &ast.structs {
            let id = self
                .struct_id(module, &item.name)
                .expect("every struct was registered");
            if self.contains_itself(Type::Struct(id)) {
                return Err(Error::RecursiveStruct(item.position, item.name.clone()));
            }
        }
        for item in &ast.enums {
            let id = self
                .enum_id(module, &item.name)
                .expect("every enum was registered");
            if self.contains_itself(Type::Enum(id)) {
                return Err(Error::RecursiveEnum(item.position, item.name.clone()));
            }
        }
        Ok(())
    }

    fn contains_itself(&self, start: Type) -> bool {
        let mut seen = HashSet::new();
        let mut pending = vec![start];
        while let Some(ty) = pending.pop() {
            let held = self.held_types(ty);
            if held.contains(&start) {
                return true;
            }
            pending.extend(held.into_iter().filter(|inner| seen.insert(*inner)));
        }
        false
    }

    /// The structs and enums a struct or an enum holds by value, thawed.
    fn held_types(&self, ty: Type) -> Vec<Type> {
        let held: Vec<Type> = match ty {
            Type::Struct(id) => self
                .struct_def(id)
                .fields
                .iter()
                .map(|field| field.ty)
                .collect(),
            Type::Enum(id) => self
                .enum_def(id)
                .variants
                .iter()
                .flat_map(|variant| variant.data.iter().copied())
                .collect(),
            _ => Vec::new(),
        };
        held.into_iter()
            .map(Type::thaw)
            .filter(|inner| matches!(inner, Type::Struct(_) | Type::Enum(_)))
            .collect()
    }

    fn ability_target(&self, module: &str, clause: &ast::Ability) -> Result<Type> {
        self.user_type(module, &clause.ty)
            .ok_or_else(|| Error::UnknownType(clause.position, clause.ty.clone()))
    }

    fn resolve_variants(&mut self, module: &str, ast: &ast::Module) -> Result<()> {
        for item in &ast.enums {
            let mut variants: Vec<EnumVariant> = Vec::with_capacity(item.variants.len());
            for written in &item.variants {
                let found = self.resolve_variant(module, ast, item, written, &variants)?;
                variants.push(found);
            }
            if variants.is_empty() {
                return Err(Error::EmptyEnum(item.position, item.name.clone()));
            }
            let id = self
                .enum_id(module, &item.name)
                .expect("every enum was registered");
            self.enums[id.0].variants = variants.into_iter().collect();
        }
        Ok(())
    }

    fn resolve_variant(
        &self,
        module: &str,
        ast: &ast::Module,
        item: &ast::Enum,
        written: &ast::Variant,
        before: &[EnumVariant],
    ) -> Result<EnumVariant> {
        if !written.name.starts_with(|c: char| c.is_ascii_uppercase()) {
            return Err(Error::EnumName(written.position, written.name.clone()));
        }
        if before.iter().any(|other| other.name == written.name) {
            let (name, variant) = (item.name.clone(), written.name.clone());
            return Err(Error::DuplicateVariant(written.position, name, variant));
        }
        let mut data = Vec::with_capacity(written.data.len());
        for datum in &written.data {
            match datum.modifier {
                Modifier::Bare | Modifier::Own { mutable: false } => {}
                Modifier::Borrow { .. } => return Err(Error::StoredBorrow(datum.position)),
                Modifier::Own { mutable: true } | Modifier::Frozen => {
                    return Err(Error::VariantDataMode(datum.position));
                }
            }
            let ty = self.resolve_type(module, &ast.imports, datum)?;
            if item.visibility == Visibility::Public && self.is_private_type(ty) {
                return Err(Error::PrivateTypeInPublic {
                    position: datum.position,
                    name: item.name.clone(),
                    ty: self.name_of(ty).into(),
                });
            }
            data.push(ty);
        }
        Ok(EnumVariant {
            name: written.name.clone(),
            data: data.into_iter().collect(),
        })
    }

    fn grant_abilities(&mut self, module: &str, ast: &ast::Module) -> Result<()> {
        for clause in &ast.abilities {
            let id = self.ability_target(module, clause)?;
            if &*clause.name != "Copy" {
                return Err(Error::UnknownAbility(clause.position, clause.name.clone()));
            }
            let copy = match id {
                Type::Enum(id) => &mut self.enums[id.0].copy,
                Type::Struct(id) => &mut self.structs[id.0].copy,
                _ => unreachable!("an ability is given to a struct or an enum"),
            };
            if mem::replace(copy, true) {
                return Err(Error::DuplicateAbility(clause.position, clause.ty.clone()));
            }
        }
        Ok(())
    }

    /// The way to a pointer that `ty` holds, by the names of the fields on the way, or `None`
    /// if `ty` is pure data. A number, a `bool` and a `c::` type are pure data, and so is a
    /// struct whose fields all are. A pointer is not, and neither is a struct that holds one.
    pub(super) fn pointer_in(&self, ty: Type) -> Option<Vec<Box<str>>> {
        match ty.thaw() {
            Type::Ptr(_) => Some(Vec::new()),
            Type::Struct(id) => self.struct_def(id).fields.iter().find_map(|field| {
                let mut path = self.pointer_in(field.ty)?;
                path.insert(0, field.name.clone());
                Some(path)
            }),
            Type::Enum(id) => self.enum_def(id).variants.iter().find_map(|variant| {
                variant.data.iter().enumerate().find_map(|(index, ty)| {
                    let mut path = self.pointer_in(*ty)?;
                    path.insert(0, format!("{}.{index}", variant.name).into());
                    Some(path)
                })
            }),
            _ => None,
        }
    }

    /// Fails if `ty` is not pure data, which is what `Copy` and freezing both ask for.
    pub(super) fn require_pure_data(&self, ty: Type, position: Position) -> Result<()> {
        match self.pointer_in(ty) {
            None => Ok(()),
            Some(_) => Err(self.not_pure(ty, position)),
        }
    }

    /// The error for a `ty` that holds a pointer, and where.
    fn not_pure(&self, ty: Type, position: Position) -> Error {
        let path = self.pointer_in(ty).unwrap_or_default();
        let why = if path.is_empty() {
            "it is a pointer".to_owned()
        } else {
            format!("its field `{}` is a pointer", path.join("."))
        };
        Error::NotPureData {
            position,
            ty: self.name_of(ty).into(),
            why,
        }
    }

    /// The type that a type name written with `#` stands for, if it can be frozen. Without
    /// the `#`, the type as it is.
    pub(super) fn resolve_written(
        &self,
        module: &str,
        imports: &[ast::Import],
        name: &ast::TypeName,
    ) -> Result<Type> {
        let ty = self.resolve_type(module, imports, name)?;
        if name.modifier == Modifier::Frozen {
            return self.frozen(ty, name.position);
        }
        Ok(ty)
    }

    /// The frozen form of `ty`, which has to be pure data.
    pub(super) fn frozen(&self, ty: Type, position: Position) -> Result<Type> {
        self.require_pure_data(ty, position)?;
        ty.freeze().ok_or_else(|| self.not_pure(ty, position))
    }

    /// A field written `#T` has to hold pure data. This waits until every struct has its fields,
    /// since a field can name a struct that is declared further down.
    fn verify_frozen_fields(&self, module: &str, ast: &ast::Module) -> Result<()> {
        for item in &ast.structs {
            let id = self
                .struct_id(module, &item.name)
                .expect("every struct was registered");
            let fields = item.fields.iter().zip(&self.struct_def(id).fields);
            for (written, field) in
                fields.filter(|(written, _)| written.ty.modifier == Modifier::Frozen)
            {
                self.require_pure_data(field.ty.thaw(), written.ty.position)?;
            }
        }
        Ok(())
    }

    /// Only pure data has `Copy`: no pointer anywhere in it, and every field has to be a
    /// number, or a struct that has `Copy`.
    fn verify_abilities(&self, module: &str, ast: &ast::Module) -> Result<()> {
        for clause in &ast.abilities {
            let id = self.ability_target(module, clause)?;
            self.require_pure_data(id, clause.position)?;
            if let Some(held) = self.uncopyable_part(id) {
                let (position, ty) = (clause.position, clause.ty.clone());
                return Err(Error::NotCopyable(position, ty, held));
            }
        }
        Ok(())
    }

    /// The name of the first field of a struct, or datum of an enum, that holds a type without
    /// `Copy`.
    fn uncopyable_part(&self, ty: Type) -> Option<Box<str>> {
        let lacks_copy = |held: Type| self.has_copy(held) == Some(false);
        match ty {
            Type::Struct(id) => {
                let fields = &self.struct_def(id).fields;
                fields
                    .iter()
                    .find(|field| lacks_copy(field.ty))
                    .map(|field| field.name.clone())
            }
            Type::Enum(id) => self.enum_def(id).variants.iter().find_map(|variant| {
                let index = variant.data.iter().position(|held| lacks_copy(*held))?;
                Some(format!("{}.{index}", variant.name).into())
            }),
            _ => None,
        }
    }

    fn declare_procs(&mut self, module: &str, ast: &ast::Module) -> Result<()> {
        for proc in &ast.procs {
            let signature = self.signature(module, ast, proc)?;
            let procs = &mut self
                .modules
                .get_mut(module)
                .expect("the module was added when its structs were registered")
                .procs;
            if procs.insert(proc.name.clone(), signature).is_some() {
                return Err(Error::DuplicateProc(proc.position, proc.name.clone()));
            }
        }
        Ok(())
    }

    fn signature(&self, module: &str, ast: &ast::Module, proc: &ast::Proc) -> Result<Signature> {
        let mut params = Vec::with_capacity(proc.params.len());
        for param in &proc.params {
            let ty = self.resolve_written(module, &ast.imports, &param.ty)?;
            if proc.kind == Kind::Func && param.ty.modifier == (Modifier::Borrow { mutable: true })
            {
                return Err(Error::FuncMutBorrow(param.ty.position));
            }
            let mode = match param.ty.modifier {
                Modifier::Bare | Modifier::Own { mutable: false } => Mode::Own,
                Modifier::Own { mutable: true } => Mode::OwnMut,
                Modifier::Borrow { mutable: true }
                    if !matches!(ty, Type::Struct(_) | Type::Enum(_)) =>
                {
                    return Err(Error::BorrowedNumber(param.ty.position));
                }
                Modifier::Borrow { mutable: false } => Mode::Ref,
                Modifier::Borrow { mutable: true } => Mode::RefMut,
                Modifier::Frozen => Mode::Frozen,
            };
            params.push(ParamSig { ty, mode });
        }
        let returns = match &proc.returns {
            None => None,
            Some(ty)
                if matches!(
                    ty.modifier,
                    Modifier::Bare | Modifier::Own { mutable: false } | Modifier::Frozen
                ) =>
            {
                Some(self.resolve_written(module, &ast.imports, ty)?)
            }
            Some(ty) => return Err(Error::ReturnedBorrow(ty.position)),
        };
        if proc.visibility == Visibility::Public {
            let mut shown = params.iter().map(|param| param.ty).chain(returns);
            if let Some(ty) = shown.find(|ty| self.is_private_type(*ty)) {
                return Err(Error::PrivateTypeInPublic {
                    position: proc.position,
                    name: proc.name.clone(),
                    ty: self.name_of(ty).into(),
                });
            }
        }
        Ok(Signature {
            kind: proc.kind,
            visibility: proc.visibility,
            params: params.into_iter().collect(),
            returns,
            position: proc.position,
        })
    }
}
