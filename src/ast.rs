//! The program as written, before names and types are resolved.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Position {
    pub(crate) line: u32,
    pub(crate) col: u32,
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.col)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnaryOp {
    Negate,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinaryOp {
    Add,
    WrappingAdd,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
}

impl BinaryOp {
    pub(crate) fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::WrappingAdd => "+%",
            Self::Subtract => "-",
            Self::Multiply => "*",
            Self::Divide => "/",
            Self::Remainder => "%",
            Self::Equal => "==",
            Self::NotEqual => "!=",
            Self::Less => "<",
            Self::LessEqual => "<=",
            Self::Greater => ">",
            Self::GreaterEqual => ">=",
            Self::And => "&&",
            Self::Or => "||",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Expr {
    pub(crate) kind: ExprKind,
    pub(crate) position: Position,
}

#[derive(Debug, Clone)]
pub(crate) enum ExprKind {
    Integer(u64),
    Float(f64),
    Bool(bool),
    /// A string literal, which is a `&c::char` that lives for the whole program.
    Str(Box<str>),
    Name(Box<str>),
    /// `base.field`.
    Field(Box<Expr>, Box<str>),
    Call(Callee, Box<[Expr]>),
    /// `receiver.name(args)`.
    Method {
        receiver: Box<Expr>,
        name: Box<str>,
        args: Box<[Expr]>,
    },
    Struct(StructLiteral),
    /// `Shape::Circle(1.5)` or `Shape::Empty`: a value of an enum.
    Variant(VariantLiteral),
    /// `&inner` or `&mut inner`.
    Borrow {
        inner: Box<Expr>,
        mutable: bool,
    },
    /// `@inner` or `@mut inner`.
    Move {
        inner: Box<Expr>,
        mutable: bool,
    },
    /// `#inner`: gives up an owned value of pure data and freezes it.
    Freeze(Box<Expr>),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    /// `value?`, or `value? { .. }`, or `value? (rest) { .. }`.
    Try(Box<Try>),
}

/// `value?` passes failure up. With a handler block, the block runs on failure instead.
#[derive(Debug, Clone)]
pub(crate) struct Try {
    pub(crate) value: Expr,
    /// The handler block of `value? { .. }`, if there is one.
    pub(crate) handler: Option<Handler>,
}

/// The block of `value? (rest) { .. }`: it runs when `value` is a failure.
#[derive(Debug, Clone)]
pub(crate) struct Handler {
    /// The name the failure is bound to, in `? (rest) { .. }`.
    pub(crate) rest: Option<Binding>,
    pub(crate) body: Box<[Stmt]>,
}

/// `Point { x: 1, y: 2 }`, or `player::Player { .. }` from another file.
#[derive(Debug, Clone)]
pub(crate) struct StructLiteral {
    pub(crate) module: Option<Box<str>>,
    pub(crate) name: Box<str>,
    /// The type arguments, if they are written: `Pair<i32, i32> { .. }`.
    pub(crate) args: Box<[TypeName]>,
    pub(crate) fields: Box<[FieldInit]>,
}

/// A variant named with its enum, as in `Shape::Circle`, or `shapes::Shape::Circle` from another
/// file.
#[derive(Debug, Clone)]
pub(crate) struct VariantPath {
    pub(crate) module: Option<Box<str>>,
    pub(crate) enum_name: Box<str>,
    /// The type arguments of the enum, if they are written: `Maybe<i32>::None`.
    pub(crate) args: Box<[TypeName]>,
    pub(crate) name: Box<str>,
}

/// `Shape::Circle(1.5)`. A variant without data is written without parentheses.
#[derive(Debug, Clone)]
pub(crate) struct VariantLiteral {
    pub(crate) path: VariantPath,
    /// The values of the variant's data, or `None` if the variant is written without `(..)`.
    pub(crate) args: Option<Box<[Expr]>>,
}

#[derive(Debug, Clone)]
pub(crate) struct FieldInit {
    pub(crate) name: Box<str>,
    pub(crate) value: Expr,
    pub(crate) position: Position,
}

/// The proc a call names: `level_up`, or `player::level_up` with a module.
#[derive(Debug, Clone)]
pub(crate) struct Callee {
    pub(crate) module: Option<Box<str>>,
    pub(crate) name: Box<str>,
    /// The type arguments, if they are written: `first<i32>(..)`.
    pub(crate) args: Box<[TypeName]>,
}

#[derive(Debug, Clone)]
pub(crate) struct Stmt {
    pub(crate) kind: StmtKind,
    pub(crate) position: Position,
}

#[derive(Debug, Clone)]
pub(crate) enum StmtKind {
    Let {
        name: Box<str>,
        /// `let mut x`: `x` can be assigned a new value.
        mutable: bool,
        /// `let x = mut value`: the value can be written to.
        writable: bool,
        annotation: Option<TypeName>,
        value: Expr,
    },
    Assign {
        /// A variable, or a field of one: the parser only lets those through.
        target: Expr,
        op: Option<BinaryOp>,
        value: Expr,
    },
    Expr(Expr),
    If {
        condition: Expr,
        then: Box<[Stmt]>,
        otherwise: Box<[Stmt]>,
    },
    While {
        condition: Expr,
        step: Option<Box<Stmt>>,
        body: Box<[Stmt]>,
    },
    /// `if value is Shape::Circle(radius) { .. } else { .. }`.
    IfIs {
        value: Expr,
        pattern: Pattern,
        then: Box<[Stmt]>,
        otherwise: Box<[Stmt]>,
    },
    /// `match value { Shape::Circle(radius) => .., .. }`.
    Match {
        value: Expr,
        arms: Box<[Arm]>,
    },
    Break,
    Continue,
    Return(Option<Expr>),
    /// `out value;`: the value of the `?` whose handler block this is in, and the end of the
    /// block.
    Out(Expr),
    /// `defer @x.free();`, `defer { .. }` or `defer (&output) { .. }`: the body runs on every
    /// exit from the scope it is in, if execution got that far.
    Defer {
        /// `defer (&output)`: the body can look at the value the proc is about to return.
        output: bool,
        body: Box<[Stmt]>,
    },
}

/// A variant and the names its data is bound to: `Shape::Rect(width, _)`.
#[derive(Debug, Clone)]
pub(crate) struct Pattern {
    pub(crate) path: VariantPath,
    pub(crate) bindings: Box<[Binding]>,
    pub(crate) position: Position,
}

/// One name of a pattern. `_` takes the data and does not name it.
#[derive(Debug, Clone)]
pub(crate) struct Binding {
    pub(crate) name: Box<str>,
    pub(crate) position: Position,
}

/// `Shape::Circle(radius) => body`.
#[derive(Debug, Clone)]
pub(crate) struct Arm {
    pub(crate) pattern: Pattern,
    pub(crate) body: Box<[Stmt]>,
}

/// What is written in front of a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Modifier {
    /// Nothing: `u32`.
    Bare,
    /// `@T` or `@mut T`.
    Own { mutable: bool },
    /// `&T` or `&mut T`.
    Borrow { mutable: bool },
    /// `#T`: a frozen value of pure data.
    Frozen,
}

#[derive(Debug, Clone)]
pub(crate) struct TypeName {
    pub(crate) modifier: Modifier,
    /// `*T`: a raw pointer to the type.
    pub(crate) pointer: bool,
    /// The file the type is in, as in `player::Player`.
    pub(crate) module: Option<Box<str>>,
    pub(crate) name: Box<str>,
    /// The type arguments of a generic type: `Pair<i32, i32>`. Empty for any other type.
    pub(crate) args: Box<[Self]>,
    pub(crate) position: Position,
}

/// A type parameter of a generic item: the `T` of `proc some<T>(a: T)`, and the bounds
/// written after `has`.
#[derive(Debug, Clone)]
pub(crate) struct TypeParam {
    pub(crate) name: Box<str>,
    pub(crate) bounds: Box<[Box<str>]>,
    pub(crate) position: Position,
}

#[derive(Debug, Clone)]
pub(crate) struct Param {
    pub(crate) name: Box<str>,
    pub(crate) ty: TypeName,
}

#[derive(Debug, Clone)]
pub(crate) struct Module {
    pub(crate) imports: Box<[Import]>,
    /// The `raw { .. }` items: C text that is copied into the file as it is.
    pub(crate) raws: Box<[RawText]>,
    pub(crate) structs: Box<[Struct]>,
    pub(crate) enums: Box<[Enum]>,
    pub(crate) abilities: Box<[Ability]>,
    pub(crate) procs: Box<[Proc]>,
}

#[derive(Debug, Clone)]
pub(crate) struct Struct {
    pub(crate) visibility: Visibility,
    /// `open struct`: every field is visible wherever the type is.
    pub(crate) open: bool,
    pub(crate) name: Box<str>,
    pub(crate) generics: Box<[TypeParam]>,
    pub(crate) fields: Box<[Field]>,
    pub(crate) position: Position,
    /// The line of the closing `}`.
    pub(crate) end_line: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct Enum {
    pub(crate) visibility: Visibility,
    pub(crate) name: Box<str>,
    pub(crate) generics: Box<[TypeParam]>,
    pub(crate) variants: Box<[Variant]>,
    pub(crate) position: Position,
    /// The line of the closing `}`.
    pub(crate) end_line: u32,
}

/// `Circle(@f32)` or `Empty`.
#[derive(Debug, Clone)]
pub(crate) struct Variant {
    pub(crate) name: Box<str>,
    /// The types of its data, in order. Empty for a variant that holds nothing.
    pub(crate) data: Box<[TypeName]>,
    pub(crate) position: Position,
}

#[derive(Debug, Clone)]
pub(crate) struct Field {
    pub(crate) name: Box<str>,
    pub(crate) ty: TypeName,
    pub(crate) position: Position,
}

/// `Stats has Copy;`.
#[derive(Debug, Clone)]
pub(crate) struct Ability {
    pub(crate) ty: Box<str>,
    /// The names given to the type's parameters: `Pair<A, B> has Copy;`.
    pub(crate) params: Box<[Box<str>]>,
    pub(crate) name: Box<str>,
    pub(crate) position: Position,
}

#[derive(Debug, Clone)]
pub(crate) struct Import {
    pub(crate) name: Box<str>,
    pub(crate) position: Position,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Visibility {
    Private,
    Public,
}

/// What a function is allowed to do, and so what it can call and be called by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `proc`: may do anything, including calling procs.
    Proc,
    /// `func`: pure, so it calls only funcs and raw functions.
    Func,
    /// `raw name(..)`: its C text is trusted, so a func may call it like a func.
    Raw,
}

#[derive(Debug, Clone)]
pub(crate) struct Proc {
    pub(crate) kind: Kind,
    pub(crate) visibility: Visibility,
    pub(crate) name: Box<str>,
    pub(crate) generics: Box<[TypeParam]>,
    pub(crate) params: Box<[Param]>,
    pub(crate) returns: Option<TypeName>,
    pub(crate) body: ProcBody,
    pub(crate) position: Position,
    /// The line of the closing `}`.
    pub(crate) end_line: u32,
}

#[derive(Debug, Clone)]
pub(crate) enum ProcBody {
    Gruv(Box<[Stmt]>),
    /// A raw function: C text, which the checker does not read.
    Raw(RawText),
}

/// C text from a `raw` block or a raw function, and where it starts.
#[derive(Debug, Clone)]
pub(crate) struct RawText {
    pub(crate) text: Box<str>,
    pub(crate) position: Position,
}
