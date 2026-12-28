//! The stable code of every kind of error, and what it means.
//!
//! A code never changes and is never reused, so tools can key on it. Codes are grouped by
//! phase: `E00xx` finding and reading files, `E01xx` the lexer, `E02xx` the parser,
//! `E03xx` the checker and `E04xx` the checks of ownership.

// A macro because the enum, the list of every code, the text of each and its meaning must
// agree, and a function cannot declare enum variants: this keeps each code on one line.
macro_rules! codes {
    ($($name:ident = $code:literal, $meaning:literal;)*) => {
        /// One kind of error.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Code {
            $($name),*
        }

        impl Code {
            /// Every code, in the order they are listed.
            pub(crate) const ALL: &'static [Self] = &[$(Self::$name),*];

            /// The code as written for people and tools: `E0301`.
            pub(crate) const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$name => $code),*
                }
            }

            /// One line about what the error means.
            pub(crate) const fn meaning(self) -> &'static str {
                match self {
                    $(Self::$name => $meaning),*
                }
            }
        }
    };
}

codes! {
    ModuleName = "E0001", "A file name cannot be a module name: use lowercase letters, digits and single underscores.";
    ImportName = "E0002", "An `import` names something that cannot be a module name.";
    ModuleNotFound = "E0003", "An `import` names a module with no file next to the main file.";
    Read = "E0004", "A file could not be read.";
    Write = "E0005", "A file could not be written.";
    CompilerMissing = "E0006", "The C compiler could not be started.";
    CompilerFailed = "E0007", "The C compiler rejected the generated code.";
    Run = "E0008", "The built program could not be run.";
    NoSuchItem = "E0009", "A function or struct asked for by name is not in the program.";
    NothingInLines = "E0010", "No function, struct or `raw` item of the file is on the lines asked for.";

    UnterminatedCBlock = "E0101", "The C text of a `raw` block never ends: its closing `}` is missing.";
    UnterminatedString = "E0102", "A string never ends: its closing quote is missing on the same line.";
    BadEscape = "E0103", "A string has an escape that does not exist.";
    UnexpectedCharacter = "E0104", "The source has a character that is not part of the language.";
    IntegerTooLarge = "E0105", "An integer literal does not fit in 64 bits.";
    InvalidFloat = "E0106", "A float literal is not valid.";

    Expected = "E0201", "The parser found something other than what the syntax needs here.";
    AssignNotAPlace = "E0202", "The left side of an assignment is not a variable or a field.";
    TooDeep = "E0203", "The code is nested too deeply.";
    RawProc = "E0204", "A `proc` is written after `raw`, and a raw function has none.";

    NoMain = "E0301", "The program has no `main` proc.";
    MainSignature = "E0302", "`main` takes parameters or returns something other than `i32` or nothing.";
    DuplicateProc = "E0303", "Two procs in one file have the same name.";
    DuplicateVariable = "E0304", "A name is declared twice in the same scope.";
    DuplicateParam = "E0305", "Two parameters of a proc have the same name.";
    UnknownType = "E0306", "A type name is not a type that exists here.";
    UnknownVariable = "E0307", "A name is not a variable in scope.";
    UnknownProc = "E0308", "A call names a proc that does not exist.";
    NotImported = "E0309", "A module is used without an `import` for it.";
    Private = "E0310", "A proc from another file is used but is not `pub`.";
    NotMutable = "E0311", "A variable that is not `let mut` is assigned to.";
    Mismatch = "E0312", "A value has a different type than the one expected.";
    InvalidOperand = "E0313", "An operator does not work on the type of its operand.";
    OutOfRange = "E0314", "A literal does not fit in its type.";
    ArgumentCount = "E0315", "A call has a different number of arguments than the proc takes.";
    NoValue = "E0316", "A call to a proc that returns nothing is used as a value.";
    UnusedExpression = "E0317", "An expression that is not a call is used as a statement.";
    OutsideLoop = "E0318", "`break` or `continue` is used outside a loop.";
    UnexpectedReturnValue = "E0319", "A proc that returns nothing returns a value.";
    MissingReturn = "E0320", "A proc that returns a value can reach its end without returning.";
    StructName = "E0321", "A struct name does not start with an uppercase letter.";
    DuplicateStruct = "E0322", "Two structs have the same name.";
    EmptyStruct = "E0323", "A struct has no fields.";
    DuplicateField = "E0324", "A struct has two fields with the same name.";
    RecursiveStruct = "E0325", "A struct contains itself, so it would be infinitely large.";
    StoredBorrow = "E0326", "A field holds a borrow, which is not supported yet.";
    ReturnedBorrow = "E0327", "A proc returns a borrow, which is not supported yet.";
    BorrowedNumber = "E0328", "A number is borrowed in a way that is undecided.";
    PrivateType = "E0329", "A type from another file is used but is not `pub`.";
    PrivateTypeInPublic = "E0330", "A `pub` item shows a type that is private.";
    UnknownAbility = "E0331", "A `has` clause names an ability that does not exist.";
    DuplicateAbility = "E0332", "A type asks for the same ability twice.";
    NotCopyable = "E0333", "A struct asks for `Copy` but one of its fields is not `Copy`.";
    NoCopy = "E0334", "`.copy()` is called on a type that has no `Copy`.";
    UnknownField = "E0335", "A struct has no field with this name.";
    PrivateField = "E0336", "A field is used outside the file that owns it.";
    PrivateConstruction = "E0337", "A struct with private fields is built outside the file that owns it.";
    NoFields = "E0338", "A field is read from a value whose type has no fields.";
    MissingField = "E0339", "A struct literal leaves out a field.";
    FieldSetTwice = "E0340", "A struct literal sets a field twice.";
    NeedsMode = "E0341", "A value that is not `Copy` is used without `@`, `&` or `.copy()`.";
    NotAPlace = "E0342", "`@`, `&` or `.copy()` is applied to something that is not a variable or a field.";
    BorrowPlacement = "E0343", "A borrow is used somewhere other than straight in a call.";
    UseAfterMove = "E0344", "A variable is used after its value was moved out of it.";
    MovedInLoop = "E0345", "A variable is moved in a loop, so the next pass would use it after it moved.";
    MovedAndUsed = "E0346", "A variable is moved and used in the same call or expression, and the order is not defined.";
    MoveBorrow = "E0347", "A borrow is moved, but only an owner can give a value away.";
    MoveField = "E0348", "A field is moved out of a struct, which is not supported yet.";
    NotWritable = "E0349", "A read-only value is written to or borrowed with `&mut`.";
    FieldNotMutable = "E0350", "A field that is not `mut` is assigned to.";
    AssignBorrow = "E0351", "A borrow is assigned to as a whole instead of to one of its fields.";
    NeedsBorrow = "E0352", "A parameter takes a borrow and the argument does not say so.";
    NeedsMove = "E0353", "A parameter takes ownership and the argument does not say so.";
    NeedsConsume = "E0354", "A method takes ownership, and the call does not start with `@`.";
    NoConsume = "E0355", "A method only borrows, and the call starts with `@`.";
    ConsumeMut = "E0356", "`@mut` on a method receiver is not supported yet.";
    UnknownMethod = "E0357", "A type has no method with this name.";
    SizedByTarget = "E0358", "A C type has a size that depends on the target, so it is not available.";
    UnknownCType = "E0359", "There is no such type in the `c` namespace.";
    VoidNeedsPointer = "E0360", "`c::void` is used other than behind a pointer.";
    PointerNeedsC = "E0361", "A pointer points to something other than a `c::` type.";
    StringNeedsBorrow = "E0362", "A string literal is used where it cannot be a `&c::char`.";
    StringType = "E0363", "A string literal is given a type other than `&c::char`.";
    CKeywordParam = "E0364", "A parameter of a raw function has the name of a C keyword.";
    LocalBorrowType = "E0365", "The type of a variable is written with `&` or `@mut`, which a variable cannot hold.";
    CopyArguments = "E0366", "`.copy()` is called with arguments.";
    FuncCallsProc = "E0367", "A `func` calls a `proc`, which may have effects.";
    FuncMutBorrow = "E0368", "A `func` takes a `&mut` parameter.";
    MainNotProc = "E0369", "`main` is written as a `func`, and it has to be a `proc`.";
    NotPureData = "E0370", "A type that holds a pointer is asked to have `Copy` or to be frozen, and only pure data can.";
    FreezeNeedsOwner = "E0371", "`#` is applied to something that is not an owned variable or a fresh value.";
    FrozenUse = "E0372", "A frozen value is moved or borrowed, and it is only passed by its name.";
    EnumName = "E0373", "An enum or one of its variants has a name that does not start with an uppercase letter.";
    DuplicateEnum = "E0374", "Two types of a file, an enum and a struct or two enums, have the same name.";
    EmptyEnum = "E0375", "An enum has no variants.";
    DuplicateVariant = "E0376", "An enum has two variants with the same name.";
    RecursiveEnum = "E0377", "An enum contains itself, so it would be infinitely large.";
    VariantDataMode = "E0378", "The data of a variant is written with `@mut` or `#`.";
    UnknownVariant = "E0379", "An enum has no variant with this name.";
    VariantData = "E0380", "A variant is made or matched with a different number of values than it holds.";
    MissingVariants = "E0381", "A `match` does not cover every variant of the enum.";
    DuplicateArm = "E0382", "A `match` has two arms for the same variant.";
    MatchValue = "E0383", "A `match` or `is` looks at something it cannot yet: `&mut`, `@mut` or a value that is not a variable or a field.";
    BorrowedByMatch = "E0384", "A value is moved or written to inside the `match` or `is` that borrows it.";
    TypeArgCount = "E0385", "A type is written with a different number of type arguments than it has type parameters.";
    TypeArgMode = "E0386", "A type argument is a borrow or a frozen value, and only a plain type is one for now.";
    CannotInfer = "E0387", "A type parameter cannot be worked out from how the generic item is used.";
    DuplicateTypeParam = "E0388", "Two type parameters of an item have the same name.";
    TypeParamName = "E0389", "A type parameter name does not start with an uppercase letter.";
    BoundsNotBuilt = "E0390", "A type parameter has a bound with `has`, which is not supported yet.";
    GenericTooDeep = "E0391", "A generic item builds a bigger type from itself on every use, so there is no end to its instances.";
    AbilityParams = "E0392", "A `has` clause on a generic type does not name its type parameters.";
    RawGeneric = "E0393", "A `raw` function has type parameters, and its C text is the same for every type.";

    NotFreed = "E0400", "An owner goes out of scope without being freed, moved or leaked, on at least one path.";
    UseAfterFree = "E0401", "A variable is used after it was freed or leaked, which includes freeing it a second time.";
    OverwritesOwner = "E0402", "A variable or field that still owns memory is given a new value, so the old one would be lost.";
    DropsOwner = "E0403", "A value that owns memory is thrown away: the result of a call that is not kept, or the `_` of a `match` that takes an owner apart.";
    CopyPointer = "E0404", "`.copy()` is called on a pointer, which owns what it points to and has to be moved.";
    DisposeArguments = "E0405", "`free` or `leak` is called with arguments.";
    DeferOutput = "E0406", "`defer (&output)` is not in the outermost scope of a function that returns a value.";
    DeferJump = "E0407", "A deferred block returns, or breaks or continues a loop that it is not inside.";
    DeferNested = "E0408", "A `defer` is written inside a deferred block.";
    HiddenFree = "E0409", "The built-in `free` is called on a value that holds a type with a `free` of its own, which the generated cleanup does not call.";
    TryOperand = "E0410", "`?` is applied to something that is not a `Maybe` or a `Result`: it is not built for other enums.";
    TryReturn = "E0411", "`?` passes a failure up, and the proc does not return a `Maybe` or a `Result` of the same kind with the same error type.";
    TryInFlight = "E0412", "A `?` can return while a value built earlier in the same expression is still held, so that value would never be freed.";
    HandlerFallsThrough = "E0413", "The handler block of a `?` can reach its end instead of ending in `out` or leaving with `return`, `break` or `continue`.";
    OutOutside = "E0414", "`out` is written outside the handler block of a `?`.";
    HandlerInHeader = "E0415", "The handler block of a `?` is written in the header of a `while`, which is not built.";
    NoRest = "E0416", "`? (name)` binds the failure of a `Maybe`, which holds no data.";
    BareType = "E0417", "A type is written without `@`, `&` or `#`, so it does not say how the value is held.";
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn codes_are_unique_and_look_like_codes() {
        let mut seen = HashSet::new();
        for code in Code::ALL {
            let text = code.as_str();
            assert!(seen.insert(text), "{text} is used twice");
            let digits = text.strip_prefix('E').unwrap_or_default();
            assert!(
                digits.len() == 4 && digits.bytes().all(|byte| byte.is_ascii_digit()),
                "{text} is `E` and four digits"
            );
        }
    }

    #[test]
    fn every_code_has_a_meaning_that_is_a_sentence() {
        for code in Code::ALL {
            assert!(
                code.meaning().ends_with('.'),
                "{} has a meaning that ends in a full stop",
                code.as_str()
            );
        }
    }
}
