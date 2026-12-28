//! What every file declares, resolved across files: its structs and the signatures of its procs.

#[cfg(test)]
mod fuzz;
mod generic;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    mem,
    rc::Rc,
};

pub(super) use generic::{Bindings, EnumRef, InstanceKey};

use super::{
    Error, Result,
    ir::{
        CType, Enum, EnumId, EnumVariant, Generic, Lines, Mode, Struct, StructField, StructId,
        Type, Types,
    },
};
use crate::{
    ast::{self, Kind, Modifier, Position, Visibility},
    lexer, parser,
};

#[derive(Debug)]
pub(super) struct ParamSig {
    pub(super) ty: Type,
    pub(super) mode: Mode,
    /// Whether the parameter is written as a bare type parameter, `a: T`, which takes the
    /// argument as it comes and only passes it on.
    pub(super) forward: bool,
}

#[derive(Debug)]
pub(super) struct Signature {
    pub(super) kind: Kind,
    pub(super) visibility: Visibility,
    pub(super) params: Box<[ParamSig]>,
    pub(super) returns: Option<Type>,
    pub(super) position: Position,
    /// For a generic proc, the placeholder of each type parameter in `params` and `returns`.
    /// Empty for any other proc, and for an instance of a generic one.
    pub(super) placeholders: Box<[Type]>,
}

/// What names can mean in a piece of code: the file it is in, the files that file imports, and
/// the type parameters in scope with what they stand for.
#[derive(Clone, Copy)]
pub(super) struct Scope<'a> {
    pub(super) module: &'a str,
    pub(super) imports: &'a [ast::Import],
    pub(super) generics: &'a [(Box<str>, Type)],
}

/// A generic struct, which becomes a struct for each list of type arguments it is used with.
#[derive(Debug)]
struct StructTemplate {
    module: Box<str>,
    imports: Box<[ast::Import]>,
    item: ast::Struct,
    copy: bool,
    /// The struct with a placeholder for each type parameter, and the placeholders. Set when
    /// the templates are validated.
    own: Option<(Vec<Type>, Type)>,
}

#[derive(Debug)]
struct EnumTemplate {
    module: Box<str>,
    imports: Box<[ast::Import]>,
    item: ast::Enum,
    copy: bool,
    own: Option<(Vec<Type>, Type)>,
}

/// A generic proc, as written, which is checked again for each list of type arguments.
#[derive(Debug)]
pub(super) struct ProcTemplate {
    pub(super) module: Box<str>,
    pub(super) imports: Box<[ast::Import]>,
    pub(super) item: ast::Proc,
}

#[derive(Debug, Default)]
struct ModuleDecls {
    procs: HashMap<Box<str>, Rc<Signature>>,
    structs: HashMap<Box<str>, StructId>,
    enums: HashMap<Box<str>, EnumId>,
    struct_templates: HashMap<Box<str>, usize>,
    enum_templates: HashMap<Box<str>, usize>,
}

/// A struct a literal names: one that is made as it is, or one that is generic.
#[derive(Debug, Clone, Copy)]
pub(super) enum StructRef {
    Plain(StructId),
    Template(usize),
}

/// What a type name in a file can name.
#[derive(Debug, Clone, Copy)]
pub(super) enum Named {
    Plain(Type),
    StructTemplate(usize),
    EnumTemplate(usize),
}

/// The declarations of every file of the program.
///
/// Instances of generic types and procs are made while the bodies are checked, so the structs
/// and enums live in an arena that grows behind a `RefCell`. Nothing holds a borrow of it
/// across a call that can grow it: a definition is handed out as an `Rc`.
///
/// Invariants, after [`declare`] succeeds: a [`StructId`] is an index into the arena's structs
/// and an [`EnumId`] one into its enums, every id in `modules` names a type of that module and
/// of that name, every field and variant datum of struct or enum type holds a valid id, and a
/// concrete struct or enum that has `Copy` is pure data: it holds only numbers and types that
/// have `Copy`, and no pointer.
#[derive(Debug, Default)]
pub(crate) struct Declarations {
    arena: RefCell<generic::Arena>,
    struct_templates: Vec<StructTemplate>,
    enum_templates: Vec<EnumTemplate>,
    proc_templates: HashMap<(Box<str>, Box<str>), ProcTemplate>,
    modules: HashMap<Box<str>, ModuleDecls>,
}

fn at(module: usize) -> impl FnOnce(Error) -> Error {
    move |error| Error::InFile(module, Box::new(error))
}

/// Every file of the program, in the order the driver loaded them, with its name.
pub(crate) type Files<'a> = [(&'a str, &'a ast::Module)];

/// The source of the types every file can use without importing anything: `Maybe` and `Result`.
const PRELUDE: &str = include_str!("declare/prelude.gruv");

/// The name of the file that [`PRELUDE`] is. Files cannot be called this, so it cannot clash.
pub(crate) const PRELUDE_MODULE: &str = "gruv";

fn prelude() -> ast::Module {
    let tokens = lexer::lex(PRELUDE).expect("the prelude is valid Gruv text");
    parser::parse(&tokens).expect("the prelude is valid Gruv")
}

pub(crate) fn declare(files: &Files<'_>) -> Result<Declarations> {
    let mut declarations = Declarations::default();
    let prelude = prelude();
    let mut files: Vec<(&str, &ast::Module)> = files.to_vec();
    // the prelude is declared first and is not a file of the program, so an error in a file
    // is still reported against its own index
    files.insert(0, (PRELUDE_MODULE, &prelude));
    let at = |index: usize| at(index.saturating_sub(1));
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
        declarations
            .validate_templates(name, module)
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
    declarations.finish_instances().map_err(|(site, error)| {
        let index = files.iter().position(|(name, _)| **name == *site);
        at(index.unwrap_or(1))(error)
    })?;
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
        let arena = self.arena.borrow();
        for (module, found) in &self.modules {
            for (name, id) in &found.structs {
                let definition = &arena.structs()[id.0];
                assert!(
                    definition.module == *module && definition.name == *name,
                    "a module maps a struct name to the struct of that name in that module"
                );
            }
        }
        let (structs, enums) = (arena.structs().len(), arena.enums().len());
        drop(arena);
        for index in 0..structs {
            let id = StructId(index);
            let definition = self.struct_def(id);
            assert!(
                !(definition.copy && definition.generic.is_concrete())
                    || self.pointer_in(Type::Struct(id)).is_none(),
                "a struct that has Copy is pure data, so it holds no pointer"
            );
            self.check_all_held(
                Type::Struct(id),
                definition.copy && definition.generic.is_concrete(),
            );
        }
        for index in 0..enums {
            let id = EnumId(index);
            let definition = self.enum_def(id);
            assert!(
                !(definition.copy && definition.generic.is_concrete())
                    || self.pointer_in(Type::Enum(id)).is_none(),
                "an enum that has Copy is pure data, so it holds no pointer"
            );
            self.check_all_held(
                Type::Enum(id),
                definition.copy && definition.generic.is_concrete(),
            );
        }
    }

    fn check_all_held(&self, holder: Type, holder_copies: bool) {
        for held in self.held_types(holder) {
            self.check_held(held, holder_copies);
        }
    }

    /// A held type names a declared type, and one that has `Copy` for what has `Copy`.
    fn check_held(&self, ty: Type, holder_copies: bool) {
        let arena = self.arena.borrow();
        let declared = match ty.thaw() {
            Type::Struct(inner) => inner.0 < arena.structs().len(),
            Type::Enum(inner) => inner.0 < arena.enums().len(),
            _ => true,
        };
        drop(arena);
        assert!(declared, "a held struct or enum is a declared one");
        assert!(
            !holder_copies || self.has_copy(ty.thaw()).unwrap_or(true),
            "pure data that has Copy only holds data that has it"
        );
    }

    /// Every struct of the program, instances of generic structs included.
    pub(crate) fn structs(&self) -> Vec<Rc<Struct>> {
        self.arena.borrow().structs().to_vec()
    }

    pub(crate) fn enums(&self) -> Vec<Rc<Enum>> {
        self.arena.borrow().enums().to_vec()
    }

    /// The structs the program writes: the ones that are not generic, and each generic one as
    /// itself, with its type parameters in the place of arguments.
    pub(crate) fn written_structs(&self) -> Vec<Rc<Struct>> {
        let plain = self
            .structs()
            .into_iter()
            .filter(|item| item.origin.is_none() && item.generic.is_concrete());
        let generic = self.struct_templates.iter().filter_map(|template| {
            let (_, Type::Struct(id)) = template.own.as_ref()? else {
                return None;
            };
            Some(self.struct_def(*id))
        });
        plain.chain(generic).collect()
    }

    /// The enums the program writes, as [`Self::written_structs`] says for structs.
    pub(crate) fn written_enums(&self) -> Vec<Rc<Enum>> {
        let plain = self
            .enums()
            .into_iter()
            .filter(|item| item.origin.is_none() && item.generic.is_concrete());
        let generic = self.enum_templates.iter().filter_map(|template| {
            let (_, Type::Enum(id)) = template.own.as_ref()? else {
                return None;
            };
            Some(self.enum_def(*id))
        });
        plain.chain(generic).collect()
    }

    pub(crate) fn types(&self) -> TypeTable {
        TypeTable {
            structs: self.structs(),
            enums: self.enums(),
        }
    }

    pub(crate) fn enum_def(&self, id: EnumId) -> Rc<Enum> {
        Rc::clone(&self.arena.borrow().enums()[id.0])
    }

    /// Whether a struct or an enum has `Copy`, and `None` for any other type.
    pub(super) fn has_copy(&self, ty: Type) -> Option<bool> {
        match ty {
            Type::Struct(id) => Some(self.struct_def(id).copy),
            Type::Enum(id) => Some(self.enum_def(id).copy),
            _ => None,
        }
    }

    pub(crate) fn struct_def(&self, id: StructId) -> Rc<Struct> {
        Rc::clone(&self.arena.borrow().structs()[id.0])
    }

    /// How a type is written in an error message.
    pub(crate) fn name_of(&self, ty: Type) -> String {
        match ty {
            Type::Struct(id) => {
                let definition = self.struct_def(id);
                self.instance_name(&definition.name, &definition.args)
            }
            Type::Enum(id) => {
                let definition = self.enum_def(id);
                self.instance_name(&definition.name, &definition.args)
            }
            Type::CType(ty) => format!("c::{}", ty.name()),
            Type::Ptr(None) => "*c::void".to_owned(),
            Type::Ptr(Some(ty)) => format!("*c::{}", ty.name()),
            Type::Frozen(_) => format!("#{}", self.name_of(ty.thaw())),
            primitive => primitive.name().to_owned(),
        }
    }

    /// `Pair<i32, i32>`, or `Point` for a type that is not generic.
    fn instance_name(&self, name: &str, args: &[Type]) -> String {
        if args.is_empty() {
            return name.to_owned();
        }
        let args: Vec<String> = args.iter().map(|arg| self.name_of(*arg)).collect();
        format!("{name}<{}>", args.join(", "))
    }

    pub(super) fn proc_signature(&self, module: &str, name: &str) -> Option<Rc<Signature>> {
        self.modules.get(module)?.procs.get(name).cloned()
    }

    /// Checks that `module` can be the file a program starts in.
    pub(crate) fn check_entry(&self, module: &str) -> Result<()> {
        let main = self.proc_signature(module, "main").ok_or(Error::NoMain)?;
        if main.kind == Kind::Func {
            return Err(Error::MainNotProc(main.position));
        }
        if !main.params.is_empty()
            || !matches!(main.returns, None | Some(Type::I32))
            || !main.placeholders.is_empty()
        {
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
            if self.type_exists(module, &item.name) {
                return Err(Error::DuplicateStruct(item.position, item.name.clone()));
            }
            let found = self
                .modules
                .get_mut(module)
                .expect("the module was added above");
            if !item.generics.is_empty() {
                found
                    .struct_templates
                    .insert(item.name.clone(), self.struct_templates.len());
                self.struct_templates.push(StructTemplate {
                    module: module.into(),
                    imports: ast.imports.clone(),
                    item: item.clone(),
                    copy: false,
                    own: None,
                });
                continue;
            }
            let id = self.arena.get_mut().add_struct(Struct {
                module: module.into(),
                name: item.name.clone(),
                args: Box::default(),
                origin: None,
                generic: Generic::Concrete,
                visibility: item.visibility,
                open: item.open,
                fields: Box::default(),
                copy: false,
                lines: Lines {
                    first: item.position.line,
                    last: item.end_line,
                },
            });
            found.structs.insert(item.name.clone(), id);
        }
        Ok(())
    }

    /// Whether the file already has a struct or an enum of this name.
    fn type_exists(&self, module: &str, name: &str) -> bool {
        self.modules.get(module).is_some_and(|found| {
            found.structs.contains_key(name)
                || found.enums.contains_key(name)
                || found.struct_templates.contains_key(name)
                || found.enum_templates.contains_key(name)
        })
    }

    fn register_enums(&mut self, module: &str, ast: &ast::Module) -> Result<()> {
        for item in &ast.enums {
            if !item.name.starts_with(|c: char| c.is_ascii_uppercase()) {
                return Err(Error::EnumName(item.position, item.name.clone()));
            }
            if self.type_exists(module, &item.name) {
                return Err(Error::DuplicateEnum(item.position, item.name.clone()));
            }
            let found = self
                .modules
                .get_mut(module)
                .expect("the module was added when its structs were registered");
            if !item.generics.is_empty() {
                found
                    .enum_templates
                    .insert(item.name.clone(), self.enum_templates.len());
                self.enum_templates.push(EnumTemplate {
                    module: module.into(),
                    imports: ast.imports.clone(),
                    item: item.clone(),
                    copy: false,
                    own: None,
                });
                continue;
            }
            let id = self.arena.get_mut().add_enum(Enum {
                module: module.into(),
                name: item.name.clone(),
                args: Box::default(),
                origin: None,
                generic: Generic::Concrete,
                visibility: item.visibility,
                variants: Box::default(),
                copy: false,
                lines: Lines {
                    first: item.position.line,
                    last: item.end_line,
                },
            });
            found.enums.insert(item.name.clone(), id);
        }
        Ok(())
    }

    fn struct_id(&self, module: &str, name: &str) -> Option<StructId> {
        self.modules.get(module)?.structs.get(name).copied()
    }

    fn enum_id(&self, module: &str, name: &str) -> Option<EnumId> {
        self.modules.get(module)?.enums.get(name).copied()
    }

    /// The struct or enum called `name` in the file `module`, which may be generic.
    fn named(&self, module: &str, name: &str) -> Option<Named> {
        let found = self.modules.get(module)?;
        if let Some(id) = found.structs.get(name) {
            return Some(Named::Plain(Type::Struct(*id)));
        }
        if let Some(id) = found.enums.get(name) {
            return Some(Named::Plain(Type::Enum(*id)));
        }
        if let Some(index) = found.struct_templates.get(name) {
            return Some(Named::StructTemplate(*index));
        }
        found
            .enum_templates
            .get(name)
            .map(|index| Named::EnumTemplate(*index))
    }

    /// Finds what a written name names, as seen from `scope`: in its own file or an imported
    /// one, and for a name with no file, among the types every file has.
    fn find_named(
        &self,
        scope: Scope<'_>,
        module: Option<&str>,
        name: &str,
        position: Position,
    ) -> Result<Named> {
        let Some(from) = module else {
            return self
                .named(scope.module, name)
                .or_else(|| self.named(PRELUDE_MODULE, name))
                .ok_or_else(|| Error::UnknownType(position, name.into()));
        };
        if from != scope.module && !scope.imports.iter().any(|import| *import.name == *from) {
            return Err(Error::NotImported(position, from.into()));
        }
        let found = self
            .named(from, name)
            .ok_or_else(|| Error::UnknownType(position, name.into()))?;
        if self.is_private_named(found) && from != scope.module {
            return Err(Error::PrivateType(position, name.into()));
        }
        Ok(found)
    }

    fn is_private_named(&self, named: Named) -> bool {
        match named {
            Named::Plain(ty) => self.is_private_type(ty),
            Named::StructTemplate(index) => {
                self.struct_templates[index].item.visibility == Visibility::Private
            }
            Named::EnumTemplate(index) => {
                self.enum_templates[index].item.visibility == Visibility::Private
            }
        }
    }

    /// The enum a written path names, as seen from `scope`: the enum of that file, or one of a
    /// file it imports, which has to be `pub`. A generic enum is a template, to be given its
    /// type arguments by the caller.
    pub(super) fn resolve_enum(
        &self,
        scope: Scope<'_>,
        path: &ast::VariantPath,
        position: Position,
    ) -> Result<EnumRef> {
        let named = self.find_named(scope, path.module.as_deref(), &path.enum_name, position)?;
        match named {
            Named::Plain(Type::Enum(id)) if path.args.is_empty() => Ok(EnumRef::Plain(id)),
            Named::Plain(Type::Enum(_)) => Err(Error::TypeArgCount {
                position,
                name: path.enum_name.clone(),
                expected: 0,
                found: path.args.len(),
            }),
            Named::EnumTemplate(index) => Ok(EnumRef::Template(index)),
            Named::Plain(_) | Named::StructTemplate(_) => {
                Err(Error::UnknownType(position, path.enum_name.clone()))
            }
        }
    }

    /// The struct a struct literal names: one that is made as it is, or a generic one that
    /// waits for its type arguments.
    pub(super) fn resolve_struct(
        &self,
        scope: Scope<'_>,
        module: Option<&str>,
        name: &str,
        position: Position,
    ) -> Result<StructRef> {
        match self.find_named(scope, module, name, position)? {
            Named::Plain(Type::Struct(id)) => Ok(StructRef::Plain(id)),
            Named::StructTemplate(index) => Ok(StructRef::Template(index)),
            Named::Plain(_) | Named::EnumTemplate(_) => {
                Err(Error::UnknownType(position, name.into()))
            }
        }
    }

    /// The type a written type name stands for, as seen from `scope`.
    pub(super) fn resolve_type(&self, scope: Scope<'_>, name: &ast::TypeName) -> Result<Type> {
        Self::require_modifier(scope, name)?;
        if name.module.as_deref() == Some("c") {
            return Self::resolve_c_type(name);
        }
        if name.pointer {
            return Err(Error::PointerNeedsC(name.position));
        }
        if name.module.is_none() {
            let parameter = scope
                .generics
                .iter()
                .find(|(written, _)| **written == *name.name);
            if let Some((_, ty)) = parameter {
                return Self::no_args(name).map(|()| *ty);
            }
            if let Some(primitive) = Type::from_name(&name.name) {
                return Self::no_args(name).map(|()| primitive);
            }
        }
        let named = self.find_named(scope, name.module.as_deref(), &name.name, name.position)?;
        match named {
            Named::Plain(ty) => Self::no_args(name).map(|()| ty),
            Named::StructTemplate(index) => {
                let args = self.resolve_args(
                    scope,
                    name,
                    self.struct_templates[index].item.generics.len(),
                )?;
                self.instantiate_struct(scope, index, &args, name.position)
                    .map(Type::Struct)
            }
            Named::EnumTemplate(index) => {
                let args =
                    self.resolve_args(scope, name, self.enum_templates[index].item.generics.len())?;
                self.instantiate_enum(scope, index, &args, name.position)
                    .map(Type::Enum)
            }
        }
    }

    /// Fails if a type is written bare. Every type says how its value is held, `@`, `&` or `#`.
    /// A type parameter is the exception, since the argument it stands for carries its own mode,
    /// and so is a pointer, which has no non-owning form to tell it from yet.
    fn require_modifier(scope: Scope<'_>, name: &ast::TypeName) -> Result<()> {
        if name.modifier != Modifier::Bare || name.pointer {
            return Ok(());
        }
        let is_parameter = name.module.is_none()
            && scope
                .generics
                .iter()
                .any(|(written, _)| **written == *name.name);
        if is_parameter {
            return Ok(());
        }
        let written = match &name.module {
            Some(module) => format!("{module}::{}", name.name),
            None => name.name.to_string(),
        };
        Err(Error::BareType(name.position, written.into()))
    }

    /// Fails if a type that is not generic is written with type arguments.
    fn no_args(name: &ast::TypeName) -> Result<()> {
        if name.args.is_empty() {
            return Ok(());
        }
        Err(Error::TypeArgCount {
            position: name.position,
            name: name.name.clone(),
            expected: 0,
            found: name.args.len(),
        })
    }

    /// The type arguments of a generic type that is written out, which have to be `expected`.
    fn resolve_args(
        &self,
        scope: Scope<'_>,
        name: &ast::TypeName,
        expected: usize,
    ) -> Result<Vec<Type>> {
        if name.args.len() != expected {
            return Err(Error::TypeArgCount {
                position: name.position,
                name: name.name.clone(),
                expected,
                found: name.args.len(),
            });
        }
        self.resolve_arg_list(scope, &name.args)
    }

    /// Type arguments that are written. They stand for a value, so a borrow or a frozen
    /// value is not one for now.
    pub(super) fn resolve_arg_list(
        &self,
        scope: Scope<'_>,
        args: &[ast::TypeName],
    ) -> Result<Vec<Type>> {
        args.iter()
            .map(|arg| {
                if !matches!(
                    arg.modifier,
                    Modifier::Bare | Modifier::Own { mutable: false }
                ) {
                    return Err(Error::TypeArgMode(arg.position));
                }
                self.resolve_type(scope, arg)
            })
            .collect()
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
        for item in ast.structs.iter().filter(|item| item.generics.is_empty()) {
            let scope = Scope {
                module,
                imports: &ast.imports,
                generics: &[],
            };
            let fields = self.resolve_struct_fields(scope, item)?;
            let id = self
                .struct_id(module, &item.name)
                .expect("every struct was registered");
            self.arena.get_mut().set_fields(id, fields);
        }
        Ok(())
    }

    /// The fields of `item`, which has at least one.
    fn resolve_struct_fields(
        &self,
        scope: Scope<'_>,
        item: &ast::Struct,
    ) -> Result<Box<[StructField]>> {
        let mut fields: Vec<StructField> = Vec::with_capacity(item.fields.len());
        for field in &item.fields {
            let found = self.resolve_field(scope, item, field, &fields)?;
            fields.push(found);
        }
        if fields.is_empty() {
            return Err(Error::EmptyStruct(item.position, item.name.clone()));
        }
        Ok(fields.into_iter().collect())
    }

    fn resolve_field(
        &self,
        scope: Scope<'_>,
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
        let mut ty = self.resolve_type(scope, &field.ty)?;
        // a type that was handed in as an argument is the user's to show: only what the item
        // itself writes can show a private type
        let shows_private = item.visibility == Visibility::Public
            && item.open
            && !Self::is_parameter(scope, &field.ty)
            && self.is_private_type(ty);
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

    /// Whether `written` is a type parameter of the item in `scope`, written bare.
    fn is_parameter(scope: Scope<'_>, written: &ast::TypeName) -> bool {
        written.module.is_none() && scope.generics.iter().any(|(name, _)| *name == written.name)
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
        for item in ast.structs.iter().filter(|item| item.generics.is_empty()) {
            let id = self
                .struct_id(module, &item.name)
                .expect("every struct was registered");
            if self.contains_itself(Type::Struct(id)) {
                return Err(Error::RecursiveStruct(item.position, item.name.clone()));
            }
        }
        for item in ast.enums.iter().filter(|item| item.generics.is_empty()) {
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

    fn resolve_variants(&mut self, module: &str, ast: &ast::Module) -> Result<()> {
        for item in ast.enums.iter().filter(|item| item.generics.is_empty()) {
            let scope = Scope {
                module,
                imports: &ast.imports,
                generics: &[],
            };
            let variants = self.resolve_enum_variants(scope, item)?;
            let id = self
                .enum_id(module, &item.name)
                .expect("every enum was registered");
            self.arena.get_mut().set_variants(id, variants);
        }
        Ok(())
    }

    /// The variants of `item`, which has at least one.
    fn resolve_enum_variants(
        &self,
        scope: Scope<'_>,
        item: &ast::Enum,
    ) -> Result<Box<[EnumVariant]>> {
        let mut variants: Vec<EnumVariant> = Vec::with_capacity(item.variants.len());
        for written in &item.variants {
            let found = self.resolve_variant(scope, item, written, &variants)?;
            variants.push(found);
        }
        if variants.is_empty() {
            return Err(Error::EmptyEnum(item.position, item.name.clone()));
        }
        Ok(variants.into_iter().collect())
    }

    fn resolve_variant(
        &self,
        scope: Scope<'_>,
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
            let ty = self.resolve_type(scope, datum)?;
            if item.visibility == Visibility::Public
                && !Self::is_parameter(scope, datum)
                && self.is_private_type(ty)
            {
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
            if &*clause.name != "Copy" {
                return Err(Error::UnknownAbility(clause.position, clause.name.clone()));
            }
            let named = self
                .named(module, &clause.ty)
                .ok_or_else(|| Error::UnknownType(clause.position, clause.ty.clone()))?;
            self.grant_copy(named, clause)?;
        }
        Ok(())
    }

    /// `Stats has Copy;`, or `Pair<A, B> has Copy;` for a generic type, which gives every
    /// instance the ability if it is pure data.
    fn grant_copy(&mut self, named: Named, clause: &ast::Ability) -> Result<()> {
        let generics = match named {
            Named::Plain(_) => 0,
            Named::StructTemplate(index) => self.struct_templates[index].item.generics.len(),
            Named::EnumTemplate(index) => self.enum_templates[index].item.generics.len(),
        };
        if clause.params.len() != generics {
            return Err(Error::AbilityParams {
                position: clause.position,
                name: clause.ty.clone(),
                expected: generics,
            });
        }
        let copy = match named {
            Named::Plain(Type::Enum(id)) => self.arena.get_mut().enum_copy_mut(id),
            Named::Plain(Type::Struct(id)) => self.arena.get_mut().struct_copy_mut(id),
            Named::Plain(_) => unreachable!("an ability is given to a struct or an enum"),
            Named::StructTemplate(index) => {
                self.arena.get_mut().copy_struct_instances(index);
                &mut self.struct_templates[index].copy
            }
            Named::EnumTemplate(index) => {
                self.arena.get_mut().copy_enum_instances(index);
                &mut self.enum_templates[index].copy
            }
        };
        if mem::replace(copy, true) {
            return Err(Error::DuplicateAbility(clause.position, clause.ty.clone()));
        }
        Ok(())
    }

    /// The way to a pointer that `ty` holds, by the names of the fields on the way, or `None`
    /// if `ty` is pure data. A number, a `bool` and a `c::` type are pure data, and so is a
    /// struct whose fields all are. A pointer is not, and neither is a struct that holds one,
    /// or a type parameter, which could be anything.
    pub(super) fn pointer_in(&self, ty: Type) -> Option<Vec<Box<str>>> {
        match ty.thaw() {
            Type::Ptr(_) => Some(Vec::new()),
            Type::Struct(id) => {
                let definition = self.struct_def(id);
                if definition.generic == Generic::Parameter {
                    return Some(Vec::new());
                }
                definition.fields.iter().find_map(|field| {
                    let mut path = self.pointer_in(field.ty)?;
                    path.insert(0, field.name.clone());
                    Some(path)
                })
            }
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

    /// Whether a value of `ty` owns memory, so it has to be freed, moved or leaked: any type
    /// that is not pure data. A pointer is an owner, and so is a struct or an enum that holds
    /// one, and a type parameter, which could stand for any of them.
    pub(crate) fn owes(&self, ty: Type) -> bool {
        self.pointer_in(ty).is_some()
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
        let is_parameter = matches!(
            ty.thaw(),
            Type::Struct(id) if self.struct_def(id).generic == Generic::Parameter
        );
        let why = if is_parameter {
            "it is a type parameter, which could be anything".to_owned()
        } else if path.is_empty() {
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
    pub(super) fn resolve_written(&self, scope: Scope<'_>, name: &ast::TypeName) -> Result<Type> {
        let ty = self.resolve_type(scope, name)?;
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
        for item in ast.structs.iter().filter(|item| item.generics.is_empty()) {
            let id = self
                .struct_id(module, &item.name)
                .expect("every struct was registered");
            let definition = self.struct_def(id);
            let fields = item.fields.iter().zip(&definition.fields);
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
            let Some(Named::Plain(id)) = self.named(module, &clause.ty) else {
                continue;
            };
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
                let definition = self.struct_def(id);
                definition
                    .fields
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
            if proc.kind == Kind::Raw && !proc.generics.is_empty() {
                return Err(Error::RawGeneric(proc.position, proc.name.clone()));
            }
            let signature = self.declared_signature(module, ast, proc)?;
            let procs = &mut self
                .modules
                .get_mut(module)
                .expect("the module was added when its structs were registered")
                .procs;
            if procs
                .insert(proc.name.clone(), Rc::new(signature))
                .is_some()
            {
                return Err(Error::DuplicateProc(proc.position, proc.name.clone()));
            }
            if !proc.generics.is_empty() {
                self.proc_templates.insert(
                    (module.into(), proc.name.clone()),
                    ProcTemplate {
                        module: module.into(),
                        imports: ast.imports.clone(),
                        item: proc.clone(),
                    },
                );
            }
        }
        Ok(())
    }

    /// The signature of a proc as it is written. A generic one has a placeholder for each of
    /// its type parameters, which nothing is known about.
    fn declared_signature(
        &self,
        module: &str,
        ast: &ast::Module,
        proc: &ast::Proc,
    ) -> Result<Signature> {
        let placeholders = self.proc_placeholders(proc)?;
        let generics = Self::bound(&proc.generics, &placeholders);
        let scope = Scope {
            module,
            imports: &ast.imports,
            generics: &generics,
        };
        let mut signature = self.signature(scope, proc)?;
        signature.placeholders = placeholders.into_iter().collect();
        Ok(signature)
    }

    /// The signature of `proc` with its type parameters standing for `generics`.
    fn signature(&self, scope: Scope<'_>, proc: &ast::Proc) -> Result<Signature> {
        let mut params = Vec::with_capacity(proc.params.len());
        for param in &proc.params {
            let ty = self.resolve_written(scope, &param.ty)?;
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
            let forward = param.ty.modifier == Modifier::Bare
                && param.ty.module.is_none()
                && param.ty.args.is_empty()
                && proc
                    .generics
                    .iter()
                    .any(|generic| generic.name == param.ty.name);
            params.push(ParamSig { ty, mode, forward });
        }
        let returns = match &proc.returns {
            None => None,
            Some(ty)
                if matches!(
                    ty.modifier,
                    Modifier::Bare | Modifier::Own { mutable: false } | Modifier::Frozen
                ) =>
            {
                Some(self.resolve_written(scope, ty)?)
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
            placeholders: Box::default(),
        })
    }
}

/// Every struct and enum of the program, held by the emitter and the tools.
#[derive(Debug)]
pub(crate) struct TypeTable {
    structs: Vec<Rc<Struct>>,
    enums: Vec<Rc<Enum>>,
}

impl TypeTable {
    pub(crate) fn view(&self) -> Types<'_> {
        Types {
            structs: &self.structs,
            enums: &self.enums,
        }
    }
}
