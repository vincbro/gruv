//! A checked program: every name is resolved and every expression has a type.

use std::rc::Rc;

use crate::ast::{BinaryOp, Position, RawText, UnaryOp, Visibility};

/// A range of lines of a file, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lines {
    pub(crate) first: u32,
    pub(crate) last: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct Struct {
    pub(crate) module: Box<str>,
    pub(crate) name: Box<str>,
    /// The type arguments of an instance of a generic struct, in the order of its parameters.
    /// Empty for a struct that is not generic.
    pub(crate) args: Box<[Type]>,
    pub(crate) origin: Option<usize>,
    pub(crate) generic: Generic,
    pub(crate) visibility: Visibility,
    pub(crate) open: bool,
    pub(crate) fields: Box<[StructField]>,
    /// Whether it `has Copy`.
    pub(crate) copy: bool,
    /// The lines of the Gruv file that it is written on.
    pub(crate) lines: Lines,
}

impl Struct {
    pub(crate) fn field(&self, name: &str) -> Option<&StructField> {
        self.fields.iter().find(|field| &*field.name == name)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct StructField {
    pub(crate) name: Box<str>,
    pub(crate) ty: Type,
    /// Whether the field is `mut`, so it can be written to.
    pub(crate) mutable: bool,
}

/// What a struct or an enum stands for in a generic item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Generic {
    /// A type that is not made of type parameters: it exists in the program.
    Concrete,
    /// A type parameter inside the body of a generic item, which nothing is known about.
    Parameter,
    /// An instance with a type parameter among its arguments, such as `Pair<T, T>` in a generic
    /// proc. It is checked and never built.
    Open,
}

impl Generic {
    /// Whether the type is part of the program, so it is defined in C and can be listed.
    pub(crate) fn is_concrete(self) -> bool {
        self == Self::Concrete
    }
}

/// The structs and enums of the whole program, which the emitter needs to name and define.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Types<'a> {
    pub(crate) structs: &'a [Rc<Struct>],
    pub(crate) enums: &'a [Rc<Enum>],
}

#[derive(Debug, Clone)]
pub(crate) struct Enum {
    pub(crate) module: Box<str>,
    pub(crate) name: Box<str>,
    /// The type arguments of an instance of a generic enum. Empty for any other enum.
    pub(crate) args: Box<[Type]>,
    pub(crate) origin: Option<usize>,
    pub(crate) generic: Generic,
    pub(crate) visibility: Visibility,
    pub(crate) variants: Box<[EnumVariant]>,
    /// Whether it `has Copy`.
    pub(crate) copy: bool,
    /// The lines of the Gruv file that it is written on.
    pub(crate) lines: Lines,
}

impl Enum {
    /// The index of the variant called `name`, and the variant.
    pub(crate) fn variant(&self, name: &str) -> Option<(usize, &EnumVariant)> {
        self.variants
            .iter()
            .enumerate()
            .find(|(_, variant)| &*variant.name == name)
    }
}

/// One way a value of an enum can be: a name and the types of the data it holds, which are
/// held by value and in order.
#[derive(Debug, Clone)]
pub(crate) struct EnumVariant {
    pub(crate) name: Box<str>,
    pub(crate) data: Box<[Type]>,
}

/// How a parameter takes its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// `@T`: ownership moves in.
    Own,
    /// `@mut T`: ownership moves in, with write access.
    OwnMut,
    /// `&T`: a read-only borrow.
    Ref,
    /// `&mut T`: a writable borrow.
    RefMut,
    /// `#T`: a frozen value, passed by its name. It is a value in C, like `@T`.
    Frozen,
}

/// A variable, or a field of one, read through its local's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) local: Box<str>,
    /// Whether the local holds a pointer, because it is a borrow.
    pub(crate) through_pointer: bool,
    pub(crate) fields: Box<[Box<str>]>,
}

#[derive(Debug)]
pub(crate) struct Module {
    pub(crate) name: Box<str>,
    /// The source file, as panic messages name it.
    pub(crate) path: Box<str>,
    pub(crate) imports: Box<[Box<str>]>,
    /// The `raw { .. }` items of the module: C text that goes into the file as it is.
    pub(crate) raws: Box<[RawText]>,
    pub(crate) procs: Box<[Proc]>,
}

#[derive(Debug)]
pub(crate) struct ProcName {
    pub(crate) module: Box<str>,
    pub(crate) name: Box<str>,
    /// The type arguments of a call to an instance of a generic proc.
    pub(crate) args: Box<[Type]>,
}

/// Which struct, as an index into the structs of the whole program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct StructId(pub(crate) usize);

/// Which enum, as an index into the enums of the whole program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct EnumId(pub(crate) usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Type {
    I8,
    I16,
    I32,
    I64,
    Isize,
    U8,
    U16,
    U32,
    U64,
    Usize,
    F32,
    F64,
    Bool,
    /// A C type, under the name C gives it: `c::char`, `c::int32_t`.
    CType(CType),
    /// `*c::void` (none) or `*c::char` and the like: an address that is only held, passed and
    /// returned. Code in `raw` is the only code that looks at what it points to.
    Ptr(Option<CType>),
    Struct(StructId),
    Enum(EnumId),
    /// `#T`: a value of pure data that nothing can write any more.
    Frozen(Plain),
}

/// What can be frozen: a type of pure data that is not itself frozen. A number is named by
/// its place in [`Type::PRIMITIVES`], so that [`Type`] stays small and `Copy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Plain {
    Primitive(usize),
    CType(CType),
    Struct(StructId),
    Enum(EnumId),
}

/// The C types that can be named, which are the ones whose size does not depend on the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CType {
    Char,
    Bool,
    Float,
    Double,
    Int8,
    Int16,
    Int32,
    Int64,
    UInt8,
    UInt16,
    UInt32,
    UInt64,
    IntPtr,
    UIntPtr,
    Size,
}

impl CType {
    const ALL: [Self; 15] = [
        Self::Char,
        Self::Bool,
        Self::Float,
        Self::Double,
        Self::Int8,
        Self::Int16,
        Self::Int32,
        Self::Int64,
        Self::UInt8,
        Self::UInt16,
        Self::UInt32,
        Self::UInt64,
        Self::IntPtr,
        Self::UIntPtr,
        Self::Size,
    ];

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|ty| ty.name() == name)
    }

    /// The name in the `c` namespace, which is the name in C.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Char => "char",
            Self::Bool => "bool",
            Self::Float => "float",
            Self::Double => "double",
            Self::Int8 => "int8_t",
            Self::Int16 => "int16_t",
            Self::Int32 => "int32_t",
            Self::Int64 => "int64_t",
            Self::UInt8 => "uint8_t",
            Self::UInt16 => "uint16_t",
            Self::UInt32 => "uint32_t",
            Self::UInt64 => "uint64_t",
            Self::IntPtr => "intptr_t",
            Self::UIntPtr => "uintptr_t",
            Self::Size => "size_t",
        }
    }
}

/// Whether `name` is a word C cannot use as a name.
pub(crate) fn is_c_keyword(name: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "alignas",
        "alignof",
        "auto",
        "bool",
        "break",
        "case",
        "char",
        "const",
        "constexpr",
        "continue",
        "default",
        "do",
        "double",
        "else",
        "enum",
        "extern",
        "false",
        "float",
        "for",
        "goto",
        "if",
        "inline",
        "int",
        "long",
        "nullptr",
        "register",
        "restrict",
        "return",
        "short",
        "signed",
        "sizeof",
        "static",
        "static_assert",
        "struct",
        "switch",
        "thread_local",
        "true",
        "typedef",
        "typeof",
        "typeof_unqual",
        "union",
        "unsigned",
        "void",
        "volatile",
        "while",
    ];
    KEYWORDS.contains(&name)
}

impl Type {
    pub(crate) const PRIMITIVES: [Self; 13] = [
        Self::I8,
        Self::I16,
        Self::I32,
        Self::I64,
        Self::Isize,
        Self::U8,
        Self::U16,
        Self::U32,
        Self::U64,
        Self::Usize,
        Self::F32,
        Self::F64,
        Self::Bool,
    ];

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::PRIMITIVES.into_iter().find(|ty| ty.name() == name)
    }

    /// The frozen form of this type, or `None` for a pointer and a type that is already
    /// frozen. Whether the type is pure data is for the caller to know: a struct is not
    /// told here.
    pub(crate) fn freeze(self) -> Option<Self> {
        let plain = match self {
            Self::CType(ty) => Plain::CType(ty),
            Self::Struct(id) => Plain::Struct(id),
            Self::Enum(id) => Plain::Enum(id),
            Self::Ptr(_) | Self::Frozen(_) => return None,
            number => Plain::Primitive(Self::PRIMITIVES.iter().position(|ty| *ty == number)?),
        };
        Some(Self::Frozen(plain))
    }

    /// The type of a copy of a value of this type: the type with nothing frozen.
    pub(crate) fn thaw(self) -> Self {
        match self {
            Self::Frozen(Plain::Primitive(index)) => Self::PRIMITIVES[index],
            Self::Frozen(Plain::CType(ty)) => Self::CType(ty),
            Self::Frozen(Plain::Struct(id)) => Self::Struct(id),
            Self::Frozen(Plain::Enum(id)) => Self::Enum(id),
            other => other,
        }
    }

    /// The name of a primitive type. A struct is named by
    /// [`Declarations::name_of`](super::Declarations::name_of).
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::I8 => "i8",
            Self::I16 => "i16",
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::Isize => "isize",
            Self::U8 => "u8",
            Self::U16 => "u16",
            Self::U32 => "u32",
            Self::U64 => "u64",
            Self::Usize => "usize",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::Bool => "bool",
            Self::CType(_) => "c type",
            Self::Ptr(_) => "pointer",
            Self::Struct(_) => "struct",
            Self::Enum(_) => "enum",
            Self::Frozen(_) => "frozen value",
        }
    }

    pub(crate) fn is_float(self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }

    pub(crate) fn is_integer(self) -> bool {
        !self.is_float()
            && !matches!(
                self,
                Self::Bool
                    | Self::CType(_)
                    | Self::Ptr(_)
                    | Self::Struct(_)
                    | Self::Enum(_)
                    | Self::Frozen(_)
            )
    }

    /// The smallest and largest value of an integer type. V0 assumes a 64-bit target.
    pub(crate) fn range(self) -> Option<(i128, i128)> {
        Some(match self {
            Self::I8 => (i8::MIN.into(), i8::MAX.into()),
            Self::I16 => (i16::MIN.into(), i16::MAX.into()),
            Self::I32 => (i32::MIN.into(), i32::MAX.into()),
            Self::I64 | Self::Isize => (i64::MIN.into(), i64::MAX.into()),
            Self::U8 => (0, u8::MAX.into()),
            Self::U16 => (0, u16::MAX.into()),
            Self::U32 => (0, u32::MAX.into()),
            Self::U64 | Self::Usize => (0, u64::MAX.into()),
            Self::F32
            | Self::F64
            | Self::Bool
            | Self::CType(_)
            | Self::Ptr(_)
            | Self::Struct(_)
            | Self::Enum(_)
            | Self::Frozen(_) => {
                return None;
            }
        })
    }
}

#[derive(Debug)]
pub(crate) struct Expr {
    pub(crate) kind: ExprKind,
    /// `None` for a call to a proc that returns nothing.
    pub(crate) ty: Option<Type>,
    pub(crate) position: Position,
}

#[derive(Debug)]
pub(crate) enum ExprKind {
    Integer(i128),
    Float(f64),
    Bool(bool),
    /// A string literal, as a C string that lives for the whole program.
    Str(Box<str>),
    /// Reads a variable or a field. A struct is read like this when it is moved or copied.
    Place(Place),
    /// The address of a place, which is how a borrow is passed.
    Borrow(Place),
    /// A struct literal, with its fields in the order they were written.
    Struct(StructId, Box<[(Box<str>, Expr)]>),
    /// A value of an enum: which variant, by its index, and the values of its data.
    Variant(EnumId, usize, Box<[Expr]>),
    Call(ProcName, Box<[Expr]>),
    /// `@x.free()` or `@x.leak()`: the value gives up its duty to be freed, and it is freed by
    /// the cleanup of its type unless `leak` is set. The expression has no value.
    Dispose {
        place: Place,
        ty: Type,
        leak: bool,
    },
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    /// The data of a variant of a value that is held in a variable and known to be that
    /// variant, which is read out of it.
    Payload {
        local: Box<str>,
        enum_id: EnumId,
        variant: usize,
        index: usize,
    },
    /// `value?` or `value? { .. }`: the value of the success variant, after the failure was
    /// passed up or handled. The statements that do that run where the expression is, before
    /// what is around it goes on.
    Try(Box<Try>),
}

/// `value?`, with what happens when `value` is a failure.
#[derive(Debug)]
pub(crate) struct Try {
    pub(crate) value: Expr,
    /// The variable that holds `value` while its variant is looked at.
    pub(crate) local: Box<str>,
    pub(crate) enum_id: EnumId,
    /// The index of the variant that is a failure (`None` or `Err`), and of the one that holds
    /// the value (`Some` or `Ok`), which is the first piece of its data.
    pub(crate) failure: usize,
    pub(crate) success: usize,
    pub(crate) exit: Exit,
}

/// What a `?` does with a failure.
#[derive(Debug)]
pub(crate) enum Exit {
    /// Returns from the proc: the deferred actions of the exit, then the `return`.
    Return(Box<[Stmt]>),
    /// Runs a handler block, which ends in `out` (the value goes to the variable `result`) or
    /// in a jump. The failure is bound to `rest`, if the block names it.
    Handle {
        result: Box<str>,
        rest: Option<Bound>,
        body: Box<[Stmt]>,
    },
}

#[derive(Debug)]
pub(crate) enum Stmt {
    Let {
        local: Box<str>,
        ty: Type,
        /// Whether the local is a borrow, which is a pointer in C.
        pointer: bool,
        value: Expr,
    },
    Assign {
        target: Place,
        value: Expr,
    },
    Expr(Expr),
    If {
        condition: Expr,
        then: Box<[Self]>,
        otherwise: Box<[Self]>,
    },
    While {
        condition: Expr,
        step: Option<Box<Self>>,
        body: Box<[Self]>,
    },
    /// `if value is Enum::Variant(..)`: the data is bound in `then`.
    IfIs {
        scrutinee: Scrutinee,
        variant: usize,
        bindings: Box<[Bound]>,
        then: Box<[Self]>,
        otherwise: Box<[Self]>,
    },
    /// A `match`: one arm for each variant of the enum, in the order they were written.
    Match {
        scrutinee: Scrutinee,
        arms: Box<[Arm]>,
    },
    Break,
    Continue,
    Return(Option<Expr>),
    /// `out`: leaves the handler block of a `?`, whose value was just stored.
    Out,
    /// Statements that run in a C block of their own: the deferred actions of an exit, in
    /// front of the `return`, `break` or `continue` they belong to.
    Block(Box<[Self]>),
}

/// The enum value that a `match` or `is` looks into, and how it holds it.
#[derive(Debug)]
pub(crate) struct Scrutinee {
    pub(crate) place: Place,
    pub(crate) enum_id: EnumId,
}

/// One piece of a variant's data, bound to a variable for the body of an arm.
#[derive(Debug)]
pub(crate) struct Bound {
    pub(crate) local: Box<str>,
    pub(crate) ty: Type,
    /// The position of the data in the variant.
    pub(crate) index: usize,
    /// Whether the local borrows the data (a pointer in C) and not takes it (a value in C).
    pub(crate) pointer: bool,
}

#[derive(Debug)]
pub(crate) struct Arm {
    pub(crate) variant: usize,
    pub(crate) bindings: Box<[Bound]>,
    pub(crate) body: Box<[Stmt]>,
}

#[derive(Debug)]
pub(crate) struct Param {
    pub(crate) local: Box<str>,
    pub(crate) ty: Type,
    pub(crate) mode: Mode,
}

#[derive(Debug)]
pub(crate) struct Proc {
    pub(crate) visibility: Visibility,
    pub(crate) name: Box<str>,
    /// The names of the type parameters of a generic proc, which is checked and not built.
    pub(crate) generics: Box<[Box<str>]>,
    /// The type arguments of an instance of a generic proc, which is built.
    pub(crate) args: Box<[Type]>,
    pub(crate) params: Box<[Param]>,
    pub(crate) returns: Option<Type>,
    pub(crate) body: Body,
    /// The lines of the Gruv file that it is written on.
    pub(crate) lines: Lines,
}

#[derive(Debug)]
pub(crate) enum Body {
    Gruv(Box<[Stmt]>),
    /// A raw function: C text, as written.
    Raw(RawText),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freezing_then_thawing_gives_the_type_back() {
        let freezable = [
            Type::I32,
            Type::Bool,
            Type::F64,
            Type::CType(CType::Char),
            Type::Struct(StructId(3)),
        ];
        for ty in freezable {
            let frozen = ty.freeze().expect("pure data can be frozen");
            assert_ne!(frozen, ty, "{ty:?} changes when frozen");
            assert_eq!(frozen.thaw(), ty, "thawing gives {ty:?} back");
            assert_eq!(frozen.freeze(), None, "a frozen type is not frozen twice");
        }
    }

    #[test]
    fn a_pointer_cannot_be_frozen() {
        assert_eq!(Type::Ptr(None).freeze(), None, "a pointer is not pure data");
    }
}
