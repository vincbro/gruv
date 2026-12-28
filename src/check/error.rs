use std::result;

use crate::{ast::Position, code::Code};

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    /// An error in one of the files of the program: an index into the files given to `declare`.
    #[error("{1}")]
    InFile(usize, Box<Self>),
    #[error("1:1: there is no `main` proc")]
    NoMain,
    #[error("{0}: `main` takes no parameters and returns `i32` or nothing")]
    MainSignature(Position),
    #[error("{0}: there is already a proc called `{1}`")]
    DuplicateProc(Position, Box<str>),
    #[error("{0}: `{1}` is already declared in this scope")]
    DuplicateVariable(Position, Box<str>),
    #[error("{0}: two parameters are called `{1}`")]
    DuplicateParam(Position, Box<str>),
    #[error("{0}: unknown type `{1}`")]
    UnknownType(Position, Box<str>),
    #[error("{0}: unknown variable `{1}`")]
    UnknownVariable(Position, Box<str>),
    #[error(
        "{0}: unknown variable `{1}`: `{1}` is a module, which is used as `{1}::item`, not `{1}.item`"
    )]
    ModuleAsVariable(Position, Box<str>),
    #[error(
        "{0}: unknown variable `{1}`: if `{1}` is a module, add `import {1};` and use it as `{1}::item`, not `{1}.item`"
    )]
    UnknownBeforeDot(Position, Box<str>),
    #[error("{0}: unknown proc `{1}`")]
    UnknownProc(Position, Box<str>),
    #[error("{0}: `{1}` is not imported, add `import {1};`")]
    NotImported(Position, Box<str>),
    #[error("{position}: `{module}::{name}` is private, mark it `pub` to use it from another file")]
    Private {
        position: Position,
        module: Box<str>,
        name: Box<str>,
    },
    #[error("{0}: `{1}` is not mutable, declare it with `let mut`")]
    NotMutable(Position, Box<str>),
    #[error("{position}: expected `{expected}`, found `{found}`")]
    Mismatch {
        position: Position,
        expected: String,
        found: String,
    },
    #[error("{position}: `{op}` does not work on `{ty}`")]
    InvalidOperand {
        position: Position,
        op: &'static str,
        ty: String,
    },
    #[error("{position}: {value} does not fit in `{ty}`")]
    OutOfRange {
        position: Position,
        value: i128,
        ty: String,
    },
    #[error("{position}: `{name}` takes {expected} arguments, found {found}")]
    ArgumentCount {
        position: Position,
        name: Box<str>,
        expected: usize,
        found: usize,
    },
    #[error("{0}: `{1}` does not return a value")]
    NoValue(Position, Box<str>),
    #[error("{0}: only a call can be used as a statement")]
    UnusedExpression(Position),
    #[error("{0}: `break` and `continue` can only be used in a loop")]
    OutsideLoop(Position),
    #[error("{0}: this proc does not return a value")]
    UnexpectedReturnValue(Position),
    #[error("{0}: `{1}` can reach its end without returning a value")]
    MissingReturn(Position, Box<str>),
    #[error("{0}: struct names start with an uppercase letter, `{1}` does not")]
    StructName(Position, Box<str>),
    #[error("{0}: there is already a struct called `{1}`")]
    DuplicateStruct(Position, Box<str>),
    #[error("{0}: `{1}` has no fields, a struct needs at least one")]
    EmptyStruct(Position, Box<str>),
    #[error("{0}: `{1}` has two fields called `{2}`")]
    DuplicateField(Position, Box<str>, Box<str>),
    #[error("{0}: `{1}` contains itself, so it would be infinitely large")]
    RecursiveStruct(Position, Box<str>),
    #[error("{0}: a field cannot hold a borrow yet, only an owned value (`@T`)")]
    StoredBorrow(Position),
    #[error("{0}: a proc cannot return a borrow yet, return an owned value (`@T`)")]
    ReturnedBorrow(Position),
    #[error(
        "{0}: a number can only be borrowed with `&` for now, writing through the borrow of a number is undecided"
    )]
    BorrowedNumber(Position),
    #[error("{0}: `{1}` is private, mark it `pub` to use it from another file")]
    PrivateType(Position, Box<str>),
    #[error("{position}: `pub` `{name}` shows the private type `{ty}`, mark it `pub` too")]
    PrivateTypeInPublic {
        position: Position,
        name: Box<str>,
        ty: Box<str>,
    },
    #[error("{0}: no ability called `{1}`, only `Copy` exists so far")]
    UnknownAbility(Position, Box<str>),
    #[error("{0}: `{1}` already has `Copy`")]
    DuplicateAbility(Position, Box<str>),
    #[error("{0}: `{1}` cannot have `Copy`, its field `{2}` does not")]
    NotCopyable(Position, Box<str>, Box<str>),
    #[error("{0}: `{1}` has no `Copy`, add `{1} has Copy;` after the struct")]
    NoCopy(Position, Box<str>),
    #[error("{position}: `{name}` has no field `{field}`")]
    UnknownField {
        position: Position,
        name: Box<str>,
        field: Box<str>,
    },
    #[error("{position}: field `{field}` of `{name}` is private to `{module}`")]
    PrivateField {
        position: Position,
        name: Box<str>,
        field: Box<str>,
        module: Box<str>,
    },
    #[error("{position}: `{name}` has private fields, make one with a proc from `{module}`")]
    PrivateConstruction {
        position: Position,
        name: Box<str>,
        module: Box<str>,
    },
    #[error("{0}: `{1}` is `{2}`, which has no fields")]
    NoFields(Position, Box<str>, String),
    #[error("{0}: this `{1}` is missing the field `{2}`")]
    MissingField(Position, Box<str>, Box<str>),
    #[error("{0}: the field `{1}` is set twice")]
    FieldSetTwice(Position, Box<str>),
    #[error(
        "{position}: `{text}` holds a `{ty}`: write `@{text}` to move it, `&{text}` to borrow it or `{text}.copy()` to copy it"
    )]
    NeedsMode {
        position: Position,
        text: String,
        ty: String,
    },
    #[error("{0}: `@`, `&` and `.copy()` apply to a variable or a field")]
    NotAPlace(Position),
    #[error("{0}: a borrow can only be passed straight to a call for now")]
    BorrowPlacement(Position),
    /// The last position is where the value was moved.
    #[error("{0}: `{1}` was moved and cannot be used")]
    UseAfterMove(Position, Box<str>, Position),
    /// The last position is where the value is moved.
    #[error("{0}: `{1}` is moved in a loop, so the next pass would use it after it moved")]
    MovedInLoop(Position, Box<str>, Position),
    #[error("{0}: `{1}` is moved and used in the same call, and the order is not defined")]
    MovedAndUsed(Position, Box<str>),
    #[error("{0}: `{1}` is a borrow, so it cannot be moved")]
    MoveBorrow(Position, Box<str>),
    #[error("{0}: moving a field out of a struct is not supported yet, use `.copy()`")]
    MoveField(Position),
    #[error("{0}: `{1}` is read-only here, so it cannot be written to or borrowed with `&mut`")]
    NotWritable(Position, String),
    #[error("{position}: field `{field}` of `{name}` is not `mut`, so it cannot change")]
    FieldNotMutable {
        position: Position,
        name: Box<str>,
        field: Box<str>,
    },
    #[error("{0}: `{1}` is a borrow, assign to one of its fields instead")]
    AssignBorrow(Position, Box<str>),
    #[error("{position}: this takes a {wanted}, write `{wanted_text}` before the argument")]
    NeedsBorrow {
        position: Position,
        wanted: &'static str,
        wanted_text: &'static str,
    },
    #[error("{position}: this takes ownership, write `{wanted}` before the argument")]
    NeedsMove {
        position: Position,
        wanted: &'static str,
    },
    #[error("{0}: `{1}` takes ownership, write `@` in front of the call, as in `@x.{1}()`")]
    NeedsConsume(Position, Box<str>),
    #[error("{0}: `{1}` only borrows, so the call should not start with `@`")]
    NoConsume(Position, Box<str>),
    #[error("{0}: `@mut` on a method receiver is not supported yet, call `{1}` as a proc")]
    ConsumeMut(Position, Box<str>),
    #[error("{0}: `{1}` has no method `{2}`")]
    UnknownMethod(Position, String, Box<str>),
    #[error(
        "{0}: `c::{1}` has no fixed size, because it depends on the target. Use a fixed-width type such as `c::int32_t` or `c::uint8_t`, and let the C code do the conversion"
    )]
    SizedByTarget(Position, Box<str>),
    #[error("{0}: there is no `c::{1}`")]
    UnknownCType(Position, Box<str>),
    #[error("{0}: `c::void` is only used behind a pointer, as `*c::void`")]
    VoidNeedsPointer(Position),
    #[error(
        "{0}: a pointer is `*c::void` or a pointer to another `c::` type for now, as `*c::char`"
    )]
    PointerNeedsC(Position),
    #[error(
        "{0}: a string literal is a `&c::char`, so it goes straight to a parameter that takes one or into `let`"
    )]
    StringNeedsBorrow(Position),
    #[error("{0}: a string literal is a `&c::char`, and this type says otherwise")]
    StringType(Position),
    #[error(
        "{0}: the C text of a raw function names the parameter `{1}`, which is a C keyword. Rename it"
    )]
    CKeywordParam(Position, Box<str>),
    #[error(
        "{0}: a variable owns its value, so its type is written `@T` or `#T`, never `&T` or `@mut T` (`let mut` makes it writable)"
    )]
    LocalBorrowType(Position),
    #[error("{0}: `.copy()` takes no arguments")]
    CopyArguments(Position),
    #[error("{0}: a `func` cannot call the proc `{1}`, make the caller a `proc` or `{1}` a `func`")]
    FuncCallsProc(Position, Box<str>),
    #[error("{0}: a `func` cannot take a `&mut`, take the value with `@mut` and return it instead")]
    FuncMutBorrow(Position),
    #[error("{0}: `main` is a `proc`, not a `func`")]
    MainNotProc(Position),
    #[error(
        "{0}: {1} is not an owned variable, so it cannot be frozen: freeze a copy with `#x.copy()`, and a value that is frozen already is passed by its name"
    )]
    FreezeNeedsOwner(Position, String),
    #[error(
        "{0}: `{1}` is frozen, pass it by its name to a parameter that takes `#T`: a frozen value has no `@`, `&` or `&mut`, and `.copy()` makes a copy that can be written"
    )]
    FrozenUse(Position, Box<str>),
    #[error(
        "{position}: `{ty}` is not pure data, {why}, and only pure data can have `Copy` or be frozen"
    )]
    NotPureData {
        position: Position,
        ty: Box<str>,
        why: String,
    },
    #[error("{0}: enum and variant names start with an uppercase letter, `{1}` does not")]
    EnumName(Position, Box<str>),
    #[error("{0}: there is already a struct or an enum called `{1}`")]
    DuplicateEnum(Position, Box<str>),
    #[error("{0}: `{1}` has no variants, an enum needs at least one")]
    EmptyEnum(Position, Box<str>),
    #[error("{0}: `{1}` has two variants called `{2}`")]
    DuplicateVariant(Position, Box<str>, Box<str>),
    #[error("{0}: `{1}` contains itself, so it would be infinitely large")]
    RecursiveEnum(Position, Box<str>),
    #[error("{0}: the data of a variant is written `T` or `@T`, which are the same")]
    VariantDataMode(Position),
    #[error("{position}: `{name}` has no variant `{variant}`")]
    UnknownVariant {
        position: Position,
        name: Box<str>,
        variant: Box<str>,
    },
    #[error("{position}: `{name}::{variant}` holds {expected} values, found {found}")]
    VariantData {
        position: Position,
        name: Box<str>,
        variant: Box<str>,
        expected: usize,
        found: usize,
    },
    #[error("{position}: this `match` does not cover {missing} of `{name}`")]
    MissingVariants {
        position: Position,
        name: Box<str>,
        missing: String,
    },
    #[error("{0}: `{1}::{2}` is matched twice")]
    DuplicateArm(Position, Box<str>, Box<str>),
    #[error(
        "{0}: `match` and `is` look at a variable or a field with `&` or `@`, or at a borrow that was passed in; `&mut` and `@mut` are not supported yet"
    )]
    MatchValue(Position),
    #[error(
        "{0}: `{1}` is borrowed by the `match` or `is` it is in, so it cannot be moved or written to here"
    )]
    BorrowedByMatch(Position, Box<str>),
    #[error("{position}: `{name}` takes {expected} type arguments, found {found}")]
    TypeArgCount {
        position: Position,
        name: Box<str>,
        expected: usize,
        found: usize,
    },
    #[error(
        "{0}: a type argument is a plain type, written `T` or `@T`: a borrow or a frozen value as an argument is not supported yet"
    )]
    TypeArgMode(Position),
    #[error(
        "{position}: cannot tell what `{parameter}` is in `{name}`, write it out with `{name}<..>`"
    )]
    CannotInfer {
        position: Position,
        parameter: Box<str>,
        name: Box<str>,
    },
    #[error("{0}: two type parameters are called `{1}`")]
    DuplicateTypeParam(Position, Box<str>),
    #[error("{0}: type parameter names start with an uppercase letter, `{1}` does not")]
    TypeParamName(Position, Box<str>),
    #[error("{0}: `{1}` has a bound with `has`, which is not supported yet")]
    BoundsNotBuilt(Position, Box<str>),
    #[error("{0}: `{1}` builds a type from itself without end, so it cannot be instantiated")]
    GenericTooDeep(Position, Box<str>),
    #[error(
        "{position}: `{name}` has {expected} type parameters, name each one: `{name}<..> has Copy;`"
    )]
    AbilityParams {
        position: Position,
        name: Box<str>,
        expected: usize,
    },
    #[error(
        "{0}: the C text of a raw function does not change with type arguments, so `{1}` cannot be generic"
    )]
    RawGeneric(Position, Box<str>),
    #[error(
        "{position}: `{name}` owns memory and {leaves}: free it with `@{name}.free()`, move it, or give up the duty to free it with `@{name}.leak()`"
    )]
    NotFreed {
        position: Position,
        name: Box<str>,
        /// Where it was last used, or declared.
        last: Position,
        /// When it goes out of reach: "is still owned when the proc returns".
        leaves: &'static str,
    },
    #[error("{0}: `{1}` is used after it was {3}, and a second `free` of it is a double free")]
    UseAfterFree(Position, Box<str>, Position, &'static str),
    #[error(
        "{0}: `{1}` still owns memory, so giving it a new value would lose it: free it or move it first"
    )]
    OverwritesOwner(Position, Box<str>),
    #[error("{0}: {1} owns memory and is thrown away: keep it, and free, move or leak it")]
    DropsOwner(Position, Box<str>),
    #[error(
        "{0}: `{1}` is a pointer and owns what it points to, so it is moved with `@{1}` and not copied"
    )]
    CopyPointer(Position, Box<str>),
    #[error("{0}: `{1}` takes no arguments")]
    DisposeArguments(Position, Box<str>),
    #[error(
        "{0}: `defer (&output)` is only allowed in the outermost scope of a proc that returns a value"
    )]
    DeferOutput(Position),
    #[error("{0}: `{1}` cannot leave a deferred block")]
    DeferJump(Position, &'static str),
    #[error("{0}: a `defer` cannot be written inside a deferred block")]
    DeferNested(Position),
    #[error(
        "{0}: `{1}` has a `free` of its own, which the generated cleanup of what holds it does not call: free `{1}` first, or leak it"
    )]
    HiddenFree(Position, Box<str>),
    #[error(
        "{0}: `?` is built for a `Maybe` and a `Result`, and this is {1}: match on it, or write it as a `match`"
    )]
    TryOperand(Position, String),
    #[error("{0}: `?` returns the failure from this proc, and {1}")]
    TryReturn(Position, String),
    #[error(
        "{0}: this `?` can return while a value built earlier in the same expression is still held, and it would never be freed: bind that value to a variable with `let` first"
    )]
    TryInFlight(Position),
    #[error(
        "{0}: `{1}` has no `@`, `&` or `#`: write `@{1}` for a value that is owned, or `&{1}` for a borrow"
    )]
    BareType(Position, Box<str>),
    #[error(
        "{0}: the handler block can reach its end: end it with `out value;`, or leave with `return`, `break` or `continue`"
    )]
    HandlerFallsThrough(Position),
    #[error("{0}: `out` is only written in the handler block of a `?`")]
    OutOutside(Position),
    #[error(
        "{0}: a handler block in the header of a `while` is not built: use `?` alone, or handle the failure before the loop"
    )]
    HandlerInHeader(Position),
    #[error(
        "{0}: `{1}` has nothing to bind: the failure of a `Maybe` holds no data, so write `? {{ .. }}`"
    )]
    NoRest(Position, Box<str>),
}

/// A place in the source that explains an error, and what happened there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Related {
    pub(crate) position: Position,
    pub(crate) note: &'static str,
}

impl Error {
    /// The stable code of this kind of error.
    pub(crate) fn code(&self) -> Code {
        match self {
            Self::InFile(_, error) => error.code(),
            Self::NoMain => Code::NoMain,
            Self::MainSignature(..) => Code::MainSignature,
            Self::DuplicateProc(..) => Code::DuplicateProc,
            Self::DuplicateVariable(..) => Code::DuplicateVariable,
            Self::DuplicateParam(..) => Code::DuplicateParam,
            Self::UnknownType(..) => Code::UnknownType,
            Self::UnknownVariable(..) | Self::ModuleAsVariable(..) | Self::UnknownBeforeDot(..) => {
                Code::UnknownVariable
            }
            Self::UnknownProc(..) => Code::UnknownProc,
            Self::NotImported(..) => Code::NotImported,
            Self::Private { .. } => Code::Private,
            Self::NotMutable(..) => Code::NotMutable,
            Self::Mismatch { .. } => Code::Mismatch,
            Self::InvalidOperand { .. } => Code::InvalidOperand,
            Self::OutOfRange { .. } => Code::OutOfRange,
            Self::ArgumentCount { .. } => Code::ArgumentCount,
            Self::NoValue(..) => Code::NoValue,
            Self::UnusedExpression(..) => Code::UnusedExpression,
            Self::OutsideLoop(..) => Code::OutsideLoop,
            Self::UnexpectedReturnValue(..) => Code::UnexpectedReturnValue,
            Self::MissingReturn(..) => Code::MissingReturn,
            Self::StructName(..) => Code::StructName,
            Self::DuplicateStruct(..) => Code::DuplicateStruct,
            Self::EmptyStruct(..) => Code::EmptyStruct,
            Self::DuplicateField(..) => Code::DuplicateField,
            Self::RecursiveStruct(..) => Code::RecursiveStruct,
            Self::StoredBorrow(..) => Code::StoredBorrow,
            Self::ReturnedBorrow(..) => Code::ReturnedBorrow,
            Self::BorrowedNumber(..) => Code::BorrowedNumber,
            Self::PrivateType(..) => Code::PrivateType,
            Self::PrivateTypeInPublic { .. } => Code::PrivateTypeInPublic,
            Self::UnknownAbility(..) => Code::UnknownAbility,
            Self::DuplicateAbility(..) => Code::DuplicateAbility,
            Self::NotCopyable(..) => Code::NotCopyable,
            Self::NoCopy(..) => Code::NoCopy,
            _ => self.later_code(),
        }
    }

    /// [`Self::code`] for the errors it does not list.
    fn later_code(&self) -> Code {
        match self {
            Self::UnknownField { .. } => Code::UnknownField,
            Self::PrivateField { .. } => Code::PrivateField,
            Self::PrivateConstruction { .. } => Code::PrivateConstruction,
            Self::NoFields(..) => Code::NoFields,
            Self::MissingField(..) => Code::MissingField,
            Self::FieldSetTwice(..) => Code::FieldSetTwice,
            Self::NeedsMode { .. } => Code::NeedsMode,
            Self::NotAPlace(..) => Code::NotAPlace,
            Self::BorrowPlacement(..) => Code::BorrowPlacement,
            Self::UseAfterMove(..) => Code::UseAfterMove,
            Self::MovedInLoop(..) => Code::MovedInLoop,
            Self::MovedAndUsed(..) => Code::MovedAndUsed,
            Self::MoveBorrow(..) => Code::MoveBorrow,
            Self::MoveField(..) => Code::MoveField,
            Self::NotWritable(..) => Code::NotWritable,
            Self::FieldNotMutable { .. } => Code::FieldNotMutable,
            Self::AssignBorrow(..) => Code::AssignBorrow,
            Self::NeedsBorrow { .. } => Code::NeedsBorrow,
            Self::NeedsMove { .. } => Code::NeedsMove,
            Self::NeedsConsume(..) => Code::NeedsConsume,
            Self::NoConsume(..) => Code::NoConsume,
            Self::ConsumeMut(..) => Code::ConsumeMut,
            Self::UnknownMethod(..) => Code::UnknownMethod,
            Self::SizedByTarget(..) => Code::SizedByTarget,
            Self::UnknownCType(..) => Code::UnknownCType,
            Self::VoidNeedsPointer(..) => Code::VoidNeedsPointer,
            Self::PointerNeedsC(..) => Code::PointerNeedsC,
            Self::StringNeedsBorrow(..) => Code::StringNeedsBorrow,
            Self::StringType(..) => Code::StringType,
            Self::CKeywordParam(..) => Code::CKeywordParam,
            Self::LocalBorrowType(..) => Code::LocalBorrowType,
            Self::CopyArguments(..) => Code::CopyArguments,
            Self::FuncCallsProc(..) => Code::FuncCallsProc,
            Self::FuncMutBorrow(..) => Code::FuncMutBorrow,
            Self::MainNotProc(..) => Code::MainNotProc,
            Self::NotPureData { .. } => Code::NotPureData,
            Self::FreezeNeedsOwner(..) => Code::FreezeNeedsOwner,
            Self::FrozenUse(..) => Code::FrozenUse,
            Self::EnumName(..) => Code::EnumName,
            Self::DuplicateEnum(..) => Code::DuplicateEnum,
            Self::EmptyEnum(..) => Code::EmptyEnum,
            Self::DuplicateVariant(..) => Code::DuplicateVariant,
            Self::RecursiveEnum(..) => Code::RecursiveEnum,
            Self::VariantDataMode(..) => Code::VariantDataMode,
            Self::UnknownVariant { .. } => Code::UnknownVariant,
            Self::VariantData { .. } => Code::VariantData,
            Self::MissingVariants { .. } => Code::MissingVariants,
            Self::DuplicateArm(..) => Code::DuplicateArm,
            Self::MatchValue(..) => Code::MatchValue,
            Self::BorrowedByMatch(..) => Code::BorrowedByMatch,
            Self::TypeArgCount { .. } => Code::TypeArgCount,
            Self::TypeArgMode(..) => Code::TypeArgMode,
            Self::CannotInfer { .. } => Code::CannotInfer,
            Self::DuplicateTypeParam(..) => Code::DuplicateTypeParam,
            Self::TypeParamName(..) => Code::TypeParamName,
            Self::BoundsNotBuilt(..) => Code::BoundsNotBuilt,
            Self::GenericTooDeep(..) => Code::GenericTooDeep,
            Self::AbilityParams { .. } => Code::AbilityParams,
            Self::RawGeneric(..) => Code::RawGeneric,
            Self::NotFreed { .. } => Code::NotFreed,
            Self::UseAfterFree(..) => Code::UseAfterFree,
            Self::OverwritesOwner(..) => Code::OverwritesOwner,
            Self::DropsOwner(..) => Code::DropsOwner,
            Self::CopyPointer(..) => Code::CopyPointer,
            Self::DisposeArguments(..) => Code::DisposeArguments,
            Self::DeferOutput(..) => Code::DeferOutput,
            Self::DeferJump(..) => Code::DeferJump,
            Self::DeferNested(..) => Code::DeferNested,
            Self::HiddenFree(..) => Code::HiddenFree,
            Self::TryOperand(..) => Code::TryOperand,
            Self::TryReturn(..) => Code::TryReturn,
            Self::TryInFlight(..) => Code::TryInFlight,
            Self::BareType(..) => Code::BareType,
            Self::HandlerFallsThrough(..) => Code::HandlerFallsThrough,
            Self::OutOutside(..) => Code::OutOutside,
            Self::HandlerInHeader(..) => Code::HandlerInHeader,
            Self::NoRest(..) => Code::NoRest,
            _ => unreachable!("`code` lists the other errors"),
        }
    }

    /// Where the error is found: the line and column in its file.
    pub(crate) fn position(&self) -> Position {
        match self {
            Self::InFile(_, error) => error.position(),
            Self::NoMain => Position { line: 1, col: 1 },
            Self::ArgumentCount { position, .. }
            | Self::FieldNotMutable { position, .. }
            | Self::InvalidOperand { position, .. }
            | Self::NotPureData { position, .. }
            | Self::Mismatch { position, .. }
            | Self::NeedsBorrow { position, .. }
            | Self::NeedsMode { position, .. }
            | Self::NeedsMove { position, .. }
            | Self::OutOfRange { position, .. }
            | Self::Private { position, .. }
            | Self::PrivateConstruction { position, .. }
            | Self::PrivateField { position, .. }
            | Self::PrivateTypeInPublic { position, .. }
            | Self::UnknownField { position, .. }
            | Self::UnknownVariant { position, .. }
            | Self::VariantData { position, .. }
            | Self::MissingVariants { position, .. }
            | Self::TypeArgCount { position, .. }
            | Self::CannotInfer { position, .. }
            | Self::AbilityParams { position, .. }
            | Self::NotFreed { position, .. }
            | Self::MainSignature(position, ..)
            | Self::DuplicateProc(position, ..)
            | Self::DuplicateVariable(position, ..)
            | Self::DuplicateParam(position, ..)
            | Self::UnknownType(position, ..)
            | Self::UnknownVariable(position, ..)
            | Self::ModuleAsVariable(position, ..)
            | Self::UnknownBeforeDot(position, ..)
            | Self::UnknownProc(position, ..)
            | Self::NotImported(position, ..)
            | Self::NotMutable(position, ..)
            | Self::NoValue(position, ..)
            | Self::UnusedExpression(position, ..)
            | Self::OutsideLoop(position, ..)
            | Self::UnexpectedReturnValue(position, ..)
            | Self::MissingReturn(position, ..)
            | Self::StructName(position, ..)
            | Self::DuplicateStruct(position, ..)
            | Self::EmptyStruct(position, ..)
            | Self::DuplicateField(position, ..)
            | Self::RecursiveStruct(position, ..)
            | Self::StoredBorrow(position, ..)
            | Self::ReturnedBorrow(position, ..)
            | Self::BorrowedNumber(position, ..)
            | Self::PrivateType(position, ..)
            | Self::UnknownAbility(position, ..)
            | Self::DuplicateAbility(position, ..)
            | Self::NotCopyable(position, ..) => *position,
            _ => self.later_position(),
        }
    }

    /// [`Self::position`] for the errors it does not list.
    fn later_position(&self) -> Position {
        match self {
            Self::NoCopy(position, ..)
            | Self::NoFields(position, ..)
            | Self::MissingField(position, ..)
            | Self::FieldSetTwice(position, ..)
            | Self::NotAPlace(position, ..)
            | Self::BorrowPlacement(position, ..)
            | Self::UseAfterMove(position, ..)
            | Self::MovedInLoop(position, ..)
            | Self::MovedAndUsed(position, ..)
            | Self::MoveBorrow(position, ..)
            | Self::MoveField(position, ..)
            | Self::NotWritable(position, ..)
            | Self::AssignBorrow(position, ..)
            | Self::NeedsConsume(position, ..)
            | Self::NoConsume(position, ..)
            | Self::ConsumeMut(position, ..)
            | Self::UnknownMethod(position, ..)
            | Self::SizedByTarget(position, ..)
            | Self::UnknownCType(position, ..)
            | Self::VoidNeedsPointer(position, ..)
            | Self::PointerNeedsC(position, ..)
            | Self::StringNeedsBorrow(position, ..)
            | Self::StringType(position, ..)
            | Self::CKeywordParam(position, ..)
            | Self::LocalBorrowType(position, ..)
            | Self::CopyArguments(position, ..)
            | Self::FuncCallsProc(position, ..)
            | Self::FuncMutBorrow(position, ..)
            | Self::MainNotProc(position, ..)
            | Self::FreezeNeedsOwner(position, ..)
            | Self::FrozenUse(position, ..)
            | Self::EnumName(position, ..)
            | Self::DuplicateEnum(position, ..)
            | Self::EmptyEnum(position, ..)
            | Self::DuplicateVariant(position, ..)
            | Self::RecursiveEnum(position, ..)
            | Self::VariantDataMode(position, ..)
            | Self::DuplicateArm(position, ..)
            | Self::MatchValue(position, ..)
            | Self::TypeArgMode(position, ..)
            | Self::RawGeneric(position, ..)
            | Self::DuplicateTypeParam(position, ..)
            | Self::TypeParamName(position, ..)
            | Self::BoundsNotBuilt(position, ..)
            | Self::GenericTooDeep(position, ..)
            | Self::UseAfterFree(position, ..)
            | Self::OverwritesOwner(position, ..)
            | Self::DropsOwner(position, ..)
            | Self::CopyPointer(position, ..)
            | Self::DisposeArguments(position, ..)
            | Self::DeferOutput(position, ..)
            | Self::DeferJump(position, ..)
            | Self::DeferNested(position, ..)
            | Self::HiddenFree(position, ..)
            | Self::TryOperand(position, ..)
            | Self::TryReturn(position, ..)
            | Self::TryInFlight(position, ..)
            | Self::BareType(position, ..)
            | Self::HandlerFallsThrough(position, ..)
            | Self::OutOutside(position, ..)
            | Self::HandlerInHeader(position, ..)
            | Self::NoRest(position, ..)
            | Self::BorrowedByMatch(position, ..) => *position,
            _ => unreachable!("`position` lists the other errors"),
        }
    }

    /// The places that led to the error, in the order they happened, before the one that
    /// [`Self::position`] gives. Empty where the checker does not record any yet.
    pub(crate) fn chain(&self) -> Vec<Related> {
        match self {
            Self::InFile(_, error) => error.chain(),
            Self::UseAfterMove(_, _, moved) => vec![Related {
                position: *moved,
                note: "moved here",
            }],
            Self::MovedInLoop(_, _, moved) => vec![Related {
                position: *moved,
                note: "moved here, and the loop goes around again",
            }],
            Self::NotFreed { position, last, .. } if last != position => vec![Related {
                position: *last,
                note: "last used here, and still owns memory",
            }],
            Self::UseAfterFree(_, _, freed, how) => vec![Related {
                position: *freed,
                note: if *how == "leaked" {
                    "leaked here"
                } else {
                    "freed here"
                },
            }],
            _ => Vec::new(),
        }
    }
}

pub(crate) type Result<T> = result::Result<T, Error>;
