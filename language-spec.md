# Language specification (draft)

2026-11-27 · Vincent Brodin

## Goals and principles

The language is a modern subset of C with additions. It compiles to C23 and focuses on performance. The language is called Gruv, source files use the `.gruv` extension and the toolchain command is `gruv`. See `toolchain-spec.md`.

- **Visible intent:** `&` lends, `@` gives and `mut` grants write access. Nothing is silently copied or cloned. Verbosity is acceptable when it makes a snippet easier to understand.
- **Ownership manages lifetimes, not exclusive mutation:** within a thread, several mutable borrows may coexist.
- **Explicit cleanup:** there is no RAII or automatic free at scope end. The optional `Shared<T>` is the one exception.
- **One mental model:** stack and heap values follow the same ownership and borrowing rules.
- **No null in safe values:** absence is expressed with `Maybe<T>`.
- **Pure and effectful functions are different keywords:** a `func` has no side effects and a `proc` may have any, so a reader can see which is which and the compiler checks it. See *Funcs and procs*.
- **Trust with visible limits:** the developer manages memory and the compiler checks it. Unchecked work is marked `raw`. Rust remains the stronger choice for safety.

## Primitive types

| Kind | Types |
| --- | --- |
| Unsigned integers | `u8` `u16` `u32` `u64` `usize` |
| Signed integers | `i8` `i16` `i32` `i64` `isize` |
| Floats | `f32` `f64` |
| Booleans | `bool` |

- There are no implicit conversions between them.
- **`+` panics on overflow, unless it is proven to fit.** A proof removes the check. How values are proven is described in `trust-spec.md`, which is still a proposal.
- `+%` wraps on overflow, as in Zig.

### Evaluation order

Operands run from left to right, always: the arguments of a call (and a method's receiver before its arguments), the operands of an operator and the fields of a struct literal in the order they are written. `&&` and `||` run their right side only if the left side does not decide the result. If two operands panic or have effects, the first one in the text happens first, and a call is finished before the next operand is read. The compiler writes this order into the C, so it does not depend on the C compiler. (Decided with the V0 compiler, which does it with temporaries.)

A variable that one operand moves cannot be used by another operand of the same call or operator, even though the order is now defined. This is stricter than it needs to be, and is open (see `HOLES.md`).

## Modules, visibility and structs

Each file is a namespace, accessed with `::`, as in `fs::open`. Everything is private to its file unless marked `pub`.

A file uses another by importing it, as in `import player;`. Imports are not passed on: if `a` imports `b`, a file that imports `a` still has to import `b` to use it.

File names are lowercase letters, digits and single underscores. They start with a letter and don't end with an underscore, which keeps the names in the generated C unambiguous. `gruv` is reserved for the runtime.

- `pub` controls who can see a type or function.
- Struct fields are private to the defining file.
- `open struct` exposes all fields to code that can see the type. It is meant for data structs, whose rules cannot rely on private functions.
- `mut` on a field still limits changes, including in an open struct.
- Returning a `&mut` borrow of a private field lets callers bypass the type's checks.

```c
pub open struct Stats {
    level: @mut u32,
    strength: @u32,
}
Stats has Copy;

pub struct User {
    id: @u64,
    name: @mut String,
}
```

Every field states what it holds: `@T` is owned, while `&T` and `&mut T` are borrowed. A struct holding a borrow cannot outlive what it borrows.

A struct is made with a literal that names every field once, in any order, as in `Stats { level: 1, strength: 10 }`. A struct from another file is named with its file, as in `player::Stats`.

- Struct names start with an uppercase letter, so that `Name {` is never mistaken for a name followed by a block.
- In the header of an `if` or `while` a literal has to be parenthesized, for the same reason.
- A struct has at least one field, since C has no empty struct.
- A literal can only be written where every field is visible: in the defining file, or for an `open struct`. Any other struct is made by a `pub` function of its file.
- A `pub` function cannot show a private type in its signature, and neither can a `pub open struct` in its fields.
- `Stats has Copy;` is an item of its own, in the file that defines the struct. Every field must be a number or a struct that has `Copy`.

**Pure data** is stored entirely by value, with no owned heap memory, resources or cleanup duty. It needs no `free`. Numbers and `bool` are pure data, and so is an enum whose variants hold only pure data and a struct whose fields are all pure data. This is worked out from the fields, with nothing to opt into. A pointer (`*T`) or a borrow in a field makes a struct not pure data. Only pure data may have `Copy`, and it must opt in with `has Copy`. Only pure data can be frozen (see *Frozen data*). *Pure data* is about memory and is not the same thing as a `func`, which is about side effects. A `c::` type holds no pointer and no cleanup, so it counts as pure data too, which is a default taken for now (see *Open questions*). `has Copy` on a struct that is not pure data is an error.

## Ownership, borrowing and mutability

**Every written type says how its value is held.** A type is written `@T` (owned), `&T` (borrowed), `&mut T` or `#T` (frozen), and never bare: `let mut at: @usize = 0;`, `len: @mut usize`, `Maybe<@i32>`. A number is no exception. The mark is noise on a number, and it is there so a reader, human or model, never has to know a default. The exceptions are a type parameter, which stands for a whole written type with its own mode (`a: T`, `Maybe<T>`), and a pointer (`*c::void`), until the second kind of pointer is decided (see *Open questions*). A bare type anywhere else is `E0417`.

**Nothing is passed as a bare named value.** Code passes a borrow, moves ownership or passes a fresh value, such as a literal or a function result. An existing borrow, or a plain `T` being forwarded in generic code, can be passed along as it is. Operators such as `a.level * a.strength` read values in place.

| Written | Meaning | Requires |
| --- | --- | --- |
| `&user` | Read-only borrow | |
| `&mut user` | Writable borrow | Write access |
| `@user` | Move ownership | Ownership |
| `@mut user` | Move ownership and request write access | Ownership |
| `#user` | Freeze, consuming the owner; gives `#User` | Ownership, no live borrows and pure data |
| `stats.copy()` | New owned copy; cannot fail | `has Copy` |
| `user.clone()?` | New owned deep clone; may fail | `has Clone` |

The same rule covers numbers: pass `@id` to give it away or `id.copy()` to keep it. Numbers have `Copy` built in. Parameters, returns and fields that hold owned values use `@`.

**`.copy()` turns a `@T` or a `&T` into a new `@T`**, for any `T` that has `Copy`. On a `&i32` it reads through the borrow. Operators read in place and need none of this: `a + b`, `a < b` and `if ready` work on variables, fields and borrows as they are. Everywhere a value is passed (an argument, `let x = ..`, `return`, a struct field, `out`), a variable has to say what happens to it.

```c
let a = 3;
let b = twice(a.copy());    // a is still here
let c = twice(@a);          // a is moved, and cannot be used
let n = a + b;              // read in place
```

```c
let user = User::new();       // owner, read-only
let other = @mut user;        // user is moved
let writer = &mut other;
let view = &writer;           // read-only, still one level
let bad = &mut view;          // error: cannot gain mut
```

### One level of borrowing

**There are no borrows of borrows.** A borrow refers to a value and carries what it has permission to do. Borrowing a borrow never adds a level.

- `&` of any borrow gives a read-only borrow of the same value.
- `&mut` of a mutable borrow refers to the same value. On a read-only borrow it is an error.
- In generics, `&T` with `T = &User` is `&User`, not `&&User`.

### Mutability

- Everything is immutable by default.
- `let mut a` allows `a` to be reassigned. `let a = mut User::new()` makes the new value writable.
- An owner can gain write access unless the value is frozen. A borrower cannot upgrade a read-only borrow.
- Writing a field requires write access to the struct and `mut` on the field. Without field `mut`, nothing stored inside it can change. Cleanup can still free it.
- A read-only borrow does not freeze a value. Other mutable borrows may change it.

### Lifetimes

- A borrow ends after its last use. `release(view)` ends it explicitly, generates no code and forbids later use of `view`. Other borrows copied from it remain live.
- A value cannot be moved or freed while it, or anything inside it, is borrowed.
- A moved variable cannot be used. The language server shows where it moved.

### Invalidating changes

**A mutable borrow of a struct gives indirect ownership of the data inside it.** The struct still owns that data. Through `&mut`, code may replace it, reallocate it, change an enum variant, or move out and free fields. It cannot move or free the borrowed struct itself.

- A moved or freed field must be restored before the function returns, exits early or makes any access that could reach it.
- `swap` is a byte-for-byte memory swap of two values of the same type. It works on mutable values you own, directly or through `&mut`.
- `replace` is a `Maybe` function that wraps `swap`: it puts in a new `Maybe` and returns the old one.

```c
proc set_title(player: &mut Player, title: @String) {
    let old = player.title.replace(Maybe::Some(@title));
    @old.free();
}
```

**Safeguard:** a call taking `&mut` cannot keep a borrow into that value's owned contents alive across it, unless it is proven that what the borrow points at still exists afterwards. A `push` keeps a borrow of an existing element, and a `clear` does not. Inside a function, invalidating changes must apply the same protection to borrows that may refer to the same value.

```c
let old_title = &player.title?;
player.set_title(@title);
old_title.print();      // error: the old text may be freed
```

**Failed consuming operations panic for now.** This applies when an operation has taken ownership and then fails. A panic stops the program without running `defer` actions. Fallible operations that only borrow, such as `clone`, still return `Result`.

## Memory and allocators

**Every owner must be freed, moved or intentionally leaked on every path.** Otherwise compilation fails. Pure data needs none of these, and `Shared<T>` handles release automatically.

- `free` consumes its value, as in `@x.free()`. It releases what `x` owns, and its heap storage if it has any. It does not free stack storage.
- The compiler generates recursive cleanup, including private fields and the active enum variant. A defining file may customize it, for example to close a file.
- Old owned values must be freed or moved before being overwritten.
- `leak` is a language operation that gives up the duty to free. Borrowed memory must still stay valid, so an arena's end still limits its life.

### Pointers and shared ownership

There is no `Box`. Pointers mostly live inside data structures.

| Type | Meaning |
| --- | --- |
| `@*T` | Owned heap pointer: checked and explicitly freed |
| `*T` | Raw pointer for manual memory management, used in `raw` code |
| `Shared<T>` | Optional reference-counted ownership with automatic release |

```c
struct List<T> {
    data: @mut *T,      // owns the allocation
    len: @mut usize,
    cap: @mut usize,
}
```

The compiler cannot know which slots of such a buffer hold live values. `List` therefore needs custom cleanup that frees its elements, then the buffer.

`Shared<T>` is not a current focus.

### Allocators

Allocators implement an `Allocator` ability. `alloc::global` is the default, a thread-safe allocator wrapping the C library's `malloc`, `realloc` and `free`.

```c
let a = user.clone()?;             // global heap
let b = user.clone(&mut arena)?;   // custom allocator
```

- Memory returns to the allocator it came from. That origin must be retained.
- A chosen allocator is passed to every nested allocation.
- Arena values cannot outlive the arena. Resetting it takes ownership and returns a new owner, so no borrows may remain.
- Arena cleanup may satisfy the free-or-leak duty for its allocations. Resources they own outside the arena still need cleanup.
- An allocator that is not thread-safe cannot be used across threads.

Heap pointers come from an allocator function built on `malloc` for the global allocator. It has its own name, tentatively `create`, and gives an `@*T`. How it reports failure is still open.

Custom allocators are a lower implementation priority.

## Functions, abilities and generics

Functions are written as `func name(param: Type) Return` or `proc name(param: Type) Return`. **A `func` has no side effects and a `proc` may have any.** The V0 compiler checks the call rule and the `&mut` rule; nothing allocates yet, so that rule has nothing to check.

```c
func power(user: &User) @u32
func new(name: @String) @User
proc inspect(user: &User)
proc update(user: &mut User)
proc store(user: @User)
```

### Funcs and procs

A **`func`** is pure: its result depends only on its arguments.

- It may call only other funcs and `raw` functions. A `raw` function is trusted and nothing checks its C body, so "a func is pure" means "pure, except for what its raws do".
- It takes `@`, `@mut` and `&` parameters, and no `&mut`.
- It cannot allocate, and it reads no mutable global state. A func that needs room is given it by its caller, as an owned value that it changes and returns: a string with `[.cap() >= 512]` goes in, the same string comes out.
- Changing an owned value it was given counts as pure. The same input gives the same result, and the caller can no longer see the old value, so the compiler can make the change in place.

A **`proc`** may call anything, including IO and allocation. It is the only kind that can reach an allocator: procs allocate and funcs compute.

- A `func` can be used where a `proc` is expected, but not the other way. Changing a `pub func` into a `proc` breaks its callers, and the reverse does not.
- The keyword is always written and never inferred. A reader and a reviewer can see that a function has no side effects, and the compiler checks it.
- A panic is not an effect.
- `main` is a `proc`, since a program that starts in a func could do nothing a caller could see. A `func main` is an error. This is a default taken for now, and not decided.
- A tag, in the proposed trust checks, can call funcs and only funcs. That is why `.len()` and `.cap()` can appear in one.

### Tags (proposed)

What the compiler knows about a value is written after its type in brackets, as in `@u8[<= 64]` or `@mut String[.cap() >= 512]`. A tag with two parts, `[P -> Q]`, says that P holds when a function is called and Q holds when it returns, and `was(x)` is the value `x` had at the call. The sigils in front of a type say how it is held, and the brackets say what is known about it. The proposal is in `trust-spec.md` and is not part of this spec yet.

**Methods** need no block. A function whose first parameter is a type from its own file can use dot syntax.

- `user.update()` adds the receiver's borrow automatically. It still requires write access.
- `user::update(&mut user)` is the explicit form, using the `user` file namespace.
- A consuming method must be visible at the call, as in `@file.close()`.
- In a consuming call, `@` applies to what the method is called on, as in `@player.title.free()`.

### Abilities

An `ability` is a set of required functions. A type opts in explicitly with `has`; a matching function name is not enough.

```c
ability Clone {
    proc clone(self: &Self, alloc: &mut Allocator = alloc::global)
        @Result<@Self, @AllocError>
}

Stats has Copy;       // generated implementation
User has Clone;       // generated implementation

File has Close {
    // your implementation of the required functions
}
```

`has Ability;` asks for the generated implementation, and is an error if one cannot be generated. `has Ability { }` supplies your own. Each function in an ability is written as a `func` or a `proc`.

An ability can take type arguments, as in Rust's traits: `i32 has Eq<i32> { .. }` is the equality of an `i32` with an `i32`, and `i32 has Copy { .. }` is its copy. The built-in numbers are meant to get theirs this way, written in Gruv (see *C types*). The V0 compiler parses neither the type arguments nor a body, and only `has Copy;` is read.

- `.copy()` requires `has Copy`. It is only for pure data and cannot fail.
- `.clone()` requires `has Clone`. It may allocate, so it returns a `Result`.
- `Clone` may be generated when every owned field supports cloning or copying.
- Borrowed fields copy the borrow and keep its lifetime limit.
- Files, locks and similar resources need their own definition of cloning, or none.

### Generics

Generics use `<T>`, and bounds use `has`. **A plain `T` takes the argument's actual mode, but the body can rely only on what the signature guarantees.** It is a tool for generic forwarding, as `Maybe` and `Result` need. Signatures should state any further permission they require.

| Parameter | Accepts | Body can |
| --- | --- | --- |
| `a: T` | Any mode, including `&`, `&mut`, `@`, `@mut` and `#` | Read it and pass it on |
| `a: mut T` | `&mut` or `@mut` | Also write to it |
| `a: @T` | Ownership | Move, free or leak it |
| `a: &T` | A borrow | Read it and pass the borrow around freely |

- What happens to the caller depends on what is passed. Passing `@name` consumes `name`, even when the parameter is a plain `T`.
- A plain `T` or `mut T` might be owned. The body must pass it on exactly once on every path: return it, or put it in something returned or passed further. It cannot drop or duplicate it.
- To use a value freely without taking ownership, require `&T`.
- A returned borrow keeps its original lifetime. A returned owner keeps its cleanup duty.
- A type argument records its mode: `Maybe<@String>` owns, `Maybe<&String>` borrows and `Maybe<#Config>` holds a frozen value.

```c
proc some<T>(a: T) Maybe<T> {
    return Maybe::Some(a);
}

// alternative calls
let x = some(&name);         // Maybe<&String>, you keep name
let y = some(@name);         // Maybe<@String>, name is consumed

struct Pair<T> {
    first: mut T,
    second: mut T,
}

proc unwrap<T>(value: @Maybe<@T>) @T

proc duplicate<T has Clone>(value: &T) @Result<@T, @AllocError> {
    return value.clone();
}

proc consume<T>(value: @T) {
    @value.free();    // no-op for plain numbers
}
```

- Generic code can use only what its bounds promise. It is checked at its definition.
- Copying a `T` requires `T has Copy`; cloning requires `T has Clone`.
- Every `@T` follows the free, move or leak rule inside generic code.
- Lifetime checks follow borrowed type arguments, as in `Pair<&User>`.
- Multiple bounds use `+`, as in `<T has Clone + Print>`.

### Closures

Closures use Rust's syntax, such as `|x| x + 1`. How captures and parameter modes follow this language's ownership rules is still open. The first version of `.map` takes closures that capture nothing.

## Enums, Maybe, Result and defer

Enum variants can hold data and are always qualified, both when creating and matching them. `Maybe<T>` is `Maybe::Some` or `Maybe::None`. `Result<T, E>` is `Result::Ok` or `Result::Err`.

```c
enum Shape {
    Circle(@f32),
    Square(@f32),
    Empty,
}

if &shape is Shape::Circle(radius) {
    draw(radius.copy());
}

match &result {
    Result::Ok(file) => file.print(),
    Result::Err(error) => error.print(),
}
```

Matching `&value` borrows its contents; matching `@value` consumes it. `if ... is` handles an optional branch, and `match` handles several cases.

**The V0 compiler builds the parts that need no generics:** `enum` declarations, making a value (`Shape::Circle(1.5)`, and `Shape::Empty` for a variant with no data), `match`, `if ... is`, and the C layout (a tag and a union, held by value, so an enum is copied or moved like a struct). It takes these defaults, which are not decided (see *Open questions*):

- A variant can hold several values, `Rect(f32, f32)`, in order. A pattern binds each by position, and `_` takes one without naming it. The data is written `T` or `@T`, which mean the same, and never `@mut`, `#` or a borrow.
- `match` names every variant exactly once, and a missing one is an error that lists what is missing (`E0381`). There is no catch-all arm until the wildcard and `? (rest)` forms are built with generics.
- `match` and `if ... is` are statements. An arm is a block, or one statement followed by a comma.
- What is looked into is a variable or a field, written `&value` (the bindings are borrows), `@value` (it is consumed and the bindings own what they take), or a borrow or a frozen value that was passed in, by its name. `&mut`, `@mut` and the result of a call wait.
- While the arms of a borrowing `match`, or the body of a borrowing `if ... is`, are running, the borrowed variable cannot be moved, written to or borrowed with `&mut` (`E0384`). This is stricter than it needs to be, and goes away with borrows that last.
- `if @value is ..` consumes `value` on both branches, since there is no `rest` to hold what is left in the `else`.
- A `pub enum` is open: whoever can see it can make and match its variants. Enum and variant names start with an uppercase letter, and an enum cannot hold itself. `==` on an enum is an error, as on a struct. A proc whose first parameter is an enum of its file is called with dot syntax like a struct's.

**The V0 compiler builds generic structs, enums and procs, and `Maybe` and `Result` as ordinary generic enums** (see `book.md`, flags 35 to 44, and *Open questions*). The arguments are worked out from what is built, from the type that is expected and from the arguments of a call, and written out when nothing fixes them (`Maybe<i32>::None`). A type argument is `T` or `@T` for now, the bounds (`T has Clone`) and a `has Copy` that is asked for one instance and not another are not built, and `Maybe` and `Result` have no methods yet. They are in the language, which means a program can name them with no import: the V0 compiler reads them from a prelude written in Gruv.

### The `?` operator

**`?` alone passes failure up. `? { }` handles it in your own block.** Both work on `Maybe` and `Result`. Neither asserts or crashes.

```c
let boss = &user.manager?;          // pass failure up

let port = config.port()? {
    out 8080;                       // becomes port
};

let backup = hero.clone()? (error) {
    error.print();
    return Result::Err(@error);       // leaves the function
};
```

- `?` alone on a `Maybe` requires a function returning `Maybe`. On a `Result`, it requires a `Result` with a compatible error and ownership of that error.
- A handler block must either `out` a value matching what success would give, or leave the current path, for example with `return`, `break` or `continue`.
- `? { }` also works after `is` with any enum. Custom enums require the block.
- There is no ternary operator, which would conflict with `?`.
- In an `if`, `while` or `match` header, a `{` after `?` starts the statement's body. Parenthesize a handler used there.
- There is no postfix `!`. Prefix `!ready` and `!=` keep their C meanings.
- Conversion between `Maybe` and `Result` is explicit.

**The V0 compiler builds `?`, handler blocks and `out` for `Maybe` and `Result`** (see `book.md`, flags 50 to 55). It takes these defaults, which are not decided (see *Open questions*):

- `?` on a `Result` needs a proc that returns a `Result` with the same error type, and on a `Maybe` one that returns a `Maybe`. Nothing is converted, so a "compatible" error is the same one. `?` on anything else is an error (`E0410`), and so is a proc that returns something else (`E0411`).
- A `?` is an exit like `return`: the owners still held are freed, moved or leaked on that path, and the deferred actions run. `?` and a handler block cannot be written in a deferred block (`E0407`).
- A `?` after an operand that holds an owner built earlier in the same expression is an error (`E0412`): `take(make(), count()?)` would lose what `make()` built.
- `out value;` is a statement of the handler block. The block must end every path in `out`, `return`, `break` or `continue` (`E0413`). `? (name) { .. }` binds the failure of a `Result` as an owner; it is an error on a `Maybe` (`E0416`), and a failure that owns memory cannot be left unbound (`E0403`). `value? (name) {` and the `{` of a header: a handler in the header of a `while` is not built (`E0415`).
- Not built: `? (rest)` after `is` and after a loop, narrowed enums, `?` on an enum of your own, and `?` on a borrow (`&user.manager?`).

### Binding what remains

`? (rest)` before a handler block binds what is left after excluding the checked variant. With `Result`, this gives the error.

- If one variant with data remains, `rest` is its data.
- If several variants remain, `rest` is a narrowed enum. `match` only needs to cover those variants.
- If the only remaining variant has no data, as with `Maybe::None`, binding it is an error.
- Ownership carries over: `&shape` borrows what remains, while `@shape` gives ownership and any cleanup duty.
- The binding is optional. When consuming, it may be omitted only if the discarded value needs no cleanup.

```c
&shape is Shape::Circle(radius)? (rest) {
    match rest {
        Shape::Square(side) => draw_square(side.copy()),
        Shape::Empty => io::println("Nothing to draw"),
    }
    return;
}
draw(radius.copy());
```

Narrowed types are inferred and cannot yet be written in signatures. They can widen back to the original enum and use the same layout. Adding a variant can change `rest` from data to a narrowed enum; the compiler should explain this where code breaks.

### Helpers

`Maybe` has `.is_some()`, `.is_none()` and `.map`; `Result` has `.is_ok()`, `.is_err()` and `.map`. The first version of `.map` takes closures that capture nothing.

### Cleanup on exit

`defer` is the only exit cleanup construct. It runs on every exit from its scope, including through `?` and handler blocks. A panic runs none. `defer (&output)` also borrows the value the function is about to return, which allows cleanup on errors only.

```c
proc copy_both(a: &User, b: &User) @Result<@Pair<@User>, @AllocError> {
    let x = a.clone()?;
    defer (&output) {
        if output is Result::Err(_) {
            @x.free();
        }
    }
    let y = b.clone()?;
    return Result::Ok(Pair<@User> { first: @x, second: @y });
}
```

- `output` is already a borrow. It cannot be kept after the deferred block. `_` ignores a value in a pattern.
- `defer (&output)` is allowed only in a function's outermost scope, in a function that returns a value.
- Deferred actions run in reverse order, only if execution reached them. A move inside one happens when it runs.
- The compiler checks ownership at every exit and rejects code it cannot prove correct. Each owner must be freed, moved or leaked exactly as required on that path.
- Return values are evaluated before deferred actions. A result cannot borrow something those actions free.
- Neither `return` nor `?` can leave a deferred block.

## Loops

Loops take inspiration from Zig. `for` lists what it loops over in parentheses and names each item between pipes. What is passed decides what the body gets, as everywhere else.

```c
for (&players) |p| {            // read each one
    p.print();
}

for (&mut players) |p| {        // change each one
    p.hp = 100;
}

for (@players) |p| {            // take each one; players is consumed
    @p.free();
}

for (0..10) |i| {               // a range, without the end
    xs.push(i.copy());
}

for (&players, 0..) |p, i| {    // with the index
    io::println("{}: {}", i, &p.name);
}

for (&names, &scores) |name, score| {   // several at once, of the same length
    io::println("{}: {}", name, score);
}
```

- A `for` over `&` or `&mut` borrows the collection while it runs, so a change that invalidates its items, such as a `push`, is an error.
- A `for` over `@` owns the items. Each one follows the free, move or leak rule in the body.
- **Leaving a `for` over `@` early is an error if what was not reached needs freeing.** Whether a value needs freeing is a tag on it. `break`, `return` and `?` are fine when nothing left behind has that tag. Otherwise, a `break` needs a `? (rest)` block after the loop, which receives what is left, including the collection's own storage. For now `return` and `?` do not go through it, so they remain errors. Nothing is freed automatically.

The `? (rest)` block runs only if the loop is left with `break`. `rest` is owned and follows the free, move or leak rule. It is the same form as binding what remains of an enum, except that a loop gives no value, so the block doesn't need to `out` or leave the path: it can run to its end and execution continues after it.

```c
for (@numbers) |n| {
    if n == 0 {
        break;
    }
}? (rest) {
    @rest.free();       // the items not reached, and the list's buffer
}
```
`while` takes a condition, and optionally an expression that runs after each pass, including after `continue`:

```c
while i < n : (i += 1) {
    step();
}
```

Loops can be labeled, as in Zig:

```c
outer: for (&rows) |row| {
    for (&row) |cell| {
        if done(cell) {
            break :outer;
        }
    }
}
```

A type can be looped over with `for` if it has the `Iter` ability, as in `Tree has Iter { ... }`.

## Strings

There is one string type. `@String` owns its text, `&String` is a pointer to some text and a length. A string literal is a `&String`.

```c
let greeting = "hello";                         // &String

let name = mut String::from("Ada Lovelace")?;   // @String
let first = &name[0..3];                        // &String, "Ada"

name[0] = 'B';
io::println(first);                             // "Bda"
```

- A slice is a borrow of the same text. Nothing is copied, so it sees changes to it.
- Slicing is written with `&`, like any other borrow. `name[0..3]` alone would read as a copy.
- A slice requires that its range still exists. `push` keeps it valid, `clear` kills it, and `pop` kills it unless the range is proven to survive.

## Threads and channels

**A thread cannot use data that another thread may change.** A read-only borrow alone is not enough, since someone else may hold `&mut`.

- A thread owns the data it changes.
- Data shared between threads must be frozen. Only pure data can be frozen, so sharing data that owns heap memory (a `String`, a `List`) is not decided.
- The owner of borrowed data must outlive the threads using it.
- Channels, modeled on Go's, move owned values between threads. What they send cannot carry unsafely shared contents.

Threads start with `std::thread::spawn()`, which returns a handle that can be watched. The standard library details will be designed later.

### Frozen data

`#T` is a frozen value. **Only an owned value of pure data can be frozen**, and `#a` consumes it. Nothing about a frozen value is borrowed, so there is no `&#`.

```c
let config = #config_data;    // #Config, and config_data is gone
start_worker(config);
start_worker(config);         // a frozen value is passed by its name, as often as you like
```

- **Freezing needs ownership.** A borrow has to be turned into an owner first, with `.copy()` or `.clone()?`, as everywhere else: `#stats.copy()`.
- **It needs pure data and no live borrows.** Pure data has no heap memory, no pointers and no cleanup duty, so there is nothing to free or to keep alive, and nothing inside can be written by someone else.
- **A frozen value is passed by its name.** It cannot change and needs no `free`, so it is the one exception to the rule that nothing is passed as a bare named value.
- **There is no thawing.** To change one, make an owned copy with `.copy()`, which is a new value that can be written.
- **The tags on a frozen value never drop**, since nothing can change it.
- **The compiler may copy it or share it.** Giving each thread its own copy and passing one shared copy cannot be told apart, so it can choose. Reads need no lock and no atomic.
- A frozen value of a type that owns heap memory is not allowed for now. The direction for sharing that is `Shared<T>`, and it is open.
- **The V0 compiler builds it** for numbers, `bool`, `c::` types and structs of them, as `#a` and the type `#T` in parameters, fields, returns and `let`. It is the plain value in C. A field written `#T` is never `mut`, and a number read out of a frozen value is a plain number. Freezing a struct with a pointer is `E0370`, a borrow or a field is `E0371`, and moving or borrowing a frozen value is `E0372`. An enum is frozen like a struct, and a frozen enum is matched by its name, with the data frozen too. Generic types wait for their own step.

## C interop

`raw` is how Gruv reaches C. It exists to port the C standard library into Gruv: `malloc`, `free`, `write` and the like get wrapped once, in `raw`, and everything above them (strings, lists, maps, the heap) is plain Gruv with no `raw`. Code outside the standard library is not expected to use it, and a count of `raw` items is the thing to watch. `raw` is only allowed at the top of a file, never inside a function. A `raw` with no name is a verbatim block, and a `raw` with a name is a function.

### Raw blocks

```c
raw {
    #include <stdio.h>
    #define LIMIT 10
    static int helper(int n) { return n + 1; }
}
```

`raw { .. }` is a verbatim copy of its text into the generated C file, after the imports and before the procs. Nothing is added: to use `printf` the file has to include `stdio.h` itself. It cannot be `pub`. The language compiler does not read or check the text. It only finds the closing brace, and knows C strings, characters and comments so that a `}` in one doesn't count. (Macros with unmatched braces are still open.)

### Raw functions

```c
raw print(input: &c::char) {
    fputs(input, stdout);
}

pub raw twice(n: @i32) @i32 {
    return n * 2;
}
```

A named `raw` has a Gruv signature and a C body, and no `func` or `proc`. Callers use it like any function, so the ordinary rules apply at the call: `@` moves, `&` and `&mut` borrow, and the arguments and result have the types the signature says. A `raw` with no name is the verbatim block above: it takes no parameters and cannot be called.

**A `proc` after `raw` is an error.** A raw function has none, and `raw proc` is a parse error (`E0204`) that says to drop the `proc`.

- **It is trusted, like `unsafe` in Rust.** A raw function can be called from a `func` as well as from a `proc`, and nothing checks that its C body has no side effects. When a program misbehaves, `raw` is the first place to look. The toolchain can count the raw functions and list the funcs that reach one.

- The body is the body of a C function. `return` leaves it, and the parameters keep the names they were written with.
- **Modes in C.** `@T` and `@mut T` are values, `&T` is a `const T *` and `&mut T` is a `T *`, so the body writes `p->x` for a borrow and `p.x` for an owned struct. A struct type is called `gs_file__Name` in C, and its fields keep their names (a name that is a C keyword gets a `_` after it).
- **The signature is trusted.** `&` promises that C only reads, `@` that it takes ownership, an `@T` result that the caller owns what it gets. Nothing checks the body against that, and the tags that survive a raw function are undecided.
- A named `raw` can be `pub`, and its prototype goes in the file's header like any function's.
- **Short names for the file's structs.** In a file that has any `raw` item, the compiler adds `typedef gs_file__Point Point;` for every struct of that file, before the first `raw` text, so the C text can write `Point` and not its long name. A name that a header also defines is a C compile error at that line, not a silent clash, so the fix is to rename the struct or leave the header out. Structs of other files keep their long names, `gs_other__Point`.
- **Errors point at your file.** The compiler writes a `#line` directive before each `raw` text, so an error from the C compiler names the `.gruv` file and the line of the text, and not the generated one. The text is compiled by the C compiler and nowhere else: the language compiler does not parse it.
- **The language server hands it to a C one.** Inside a `raw { .. }` or the body of a named `raw`, the Gruv language server forwards completion, hover and diagnostics to a C language server (clangd) that is pointed at the generated file, and maps positions back through the `#line` directives. This is a goal for the toolchain, and nothing of it is built.
- It can `return` from itself and nothing more. Preventing `longjmp` from escaping is the programmer's responsibility.

### C types

**The `c` namespace uses the names C uses**, one for one, so `c::char` is `char` and `c::int32_t` is `int32_t`. The ones that exist are the types whose size does not depend on the target:

| Name | Name |
| --- | --- |
| `c::char` | `c::bool` |
| `c::float` | `c::double` |
| `c::int8_t` `c::int16_t` `c::int32_t` `c::int64_t` | `c::uint8_t` `c::uint16_t` `c::uint32_t` `c::uint64_t` |
| `c::intptr_t` `c::uintptr_t` | `c::size_t` |

C's `int`, `long`, `short`, `unsigned` and `signed` are not Gruv types, because their size depends on the target, and naming one is a compile error that suggests a fixed-width type. A raw function that wraps a C function taking an `int` declares an `i32` (or `c::int32_t`) and converts inside its body, which is the raw author's job. Any other name is an error: there is no `c::quad`.

**The `c::` types are not numbers.** They can be held, passed, returned and kept in fields, but there is no arithmetic, no literal for them and no conversion yet. A value of one comes from a raw function that returns it, or, for `c::char`, from a string literal. The conversions to the Gruv type of the same size are the `Into` ability, which waits for abilities with methods (see *Abilities*).

**Gruv's numbers are the C99 exact-width types**: `i32` is `int32_t`, `u8` is `uint8_t`, `isize` and `usize` are `intptr_t` and `uintptr_t`, `f32` and `f64` are `float` and `double`. The direction is that the compiler only knows the `c::` types, and the Gruv ones, `i32` and the rest, are written in Gruv on top of them, with `Copy`, `Eq`, `Add` and `Into` written by hand as abilities, as Rust does with its lang items. The compiler keeps them built in until abilities with methods exist.

**Raw pointers are `*T`**, as in the guide's table of pointer types. The ones that exist are **`*c::void`**, which is `void *`, and a pointer to any other `c::` type, such as `*c::char` or `*c::uint8_t`. A pointer can be held in a variable or a field, passed and returned, and nothing else: no arithmetic, no dereference, and no `*i32` or `*Point` yet. Only `raw` code looks at what it points to. It is how the heap is reached before there is a `Box`. `&` is a different thing: a checked borrow with a tag for where its data lives and for how long, which cannot be kept in a field or freed. `&c::void` is a `const void *` and `&mut c::void` is a `void *` that are borrows, so they follow the borrow rules. A `*` does not, which is why it can be owned by a struct and why it is unchecked.

A `*c::void` is not yet protected from being copied or leaked (see *Open questions*).

### String literals

`"text"` is a `&c::char` that lives for the whole program, the one borrow that has a tag that always holds. It can go straight to a parameter that takes a `&c::char`, or be kept with `let`:

```c
let greeting: &c::char = "Hello, World\n";
print(greeting);
```

The escapes are `\n`, `\t`, `\r`, `\0`, `\\` and `\"`, a literal ends on its line, and the text is written to C as UTF-8 with the non-ASCII bytes as octal escapes. It is a C string, so it ends at the first `\0`. A literal in any other place is an error for now. `str` will be a struct that wraps a `*c::char` with its length and the rest of what a modern string has, and takes its API from Rust's `str`. It wraps a `*` and not a `&` because a `&` cannot be kept in a field until the tags exist (flag 10 in the book). When they do, `str` can wrap a `&c::char`, and then the compiler checks that the text outlives it. `String` owns a `*c::char` too. Both come after the heap.

### Calling C directly

Not decided. The earlier sketch, `c::stdio::puts(..)` in a proc, needs the compiler to know the types of C functions, through a declaration in Gruv or by reading the header. Until then a raw function wraps each call. Underscores in C names would map to sub-namespaces through explicit binding rules, not blind splitting, so names such as `size_t` stay sensible.

## Compiling to C23

**The language compiler enforces ownership and lifetimes.** They exist only as compile-time rules, and the output is ordinary C23.

| Language type | C type |
| --- | --- |
| `&User` | `const User *` |
| `&mut User` | `User *` |
| `@User` | `User` |
| `@*User` and `*User` | `User *` |
| `#User` | `User`, or `const User *` |

- `let` provides type inference in the language. The compiler emits explicit C types, not `auto`.
- It emits `const` mainly in function signatures and simple pointers. C's `const` is not the source of enforcement.
- An owner gaining write access may need a cast. Writable storage must therefore never be emitted as a `const` object. String literals and `const` globals cannot become owners.
- Aliasing pointers are never marked `restrict`.
- A frozen value may be passed by value or as a pointer to one shared copy. It cannot change, so the difference cannot be seen.
- The compiler inserts `defer` actions at the relevant exits.
- Generics are monomorphized: each concrete type used gets its own C version. This avoids runtime dispatch but can increase code size.
- C declarations must state whether they borrow, take or return ownership, and which deallocator applies.

## Example program

This program shows moves, borrows, copying, cloning, a replacement through `&mut` and explicit cleanup. Functions that only read or build a value are `func`s, and the ones that change something or print are `proc`s. `String`, `io` and struct literal syntax are placeholders.

`player.gruv`

```c
import io;

pub open struct Stats {
    level: @mut u32,
    strength: @u32,
}
Stats has Copy;

pub struct Player {
    id: @u64,
    name: @mut String,
    title: @mut Maybe<@String>,
    stats: @mut Stats,
}
Player has Clone;

pub func new(id: @u64, name: @String) @Player {
    return Player {
        id: @id,
        name: @name,
        title: Maybe::None,
        stats: Stats { level: 1, strength: 10 },
    };
}

func score(stats: @Stats) @u32 {
    return stats.level * stats.strength;
}

pub func power(player: &Player) @u32 {
    return score(player.stats.copy());
}

pub proc level_up(player: &mut Player) {
    player.stats.level += 1;
}

pub proc set_title(player: &mut Player, title: @String) {
    let old = player.title.replace(Maybe::Some(@title));
    @old.free();
}

pub func title_length(player: &Player) @Maybe<@usize> {
    let title = &player.title?;
    return Maybe::Some(title.len());
}

pub proc print(player: &Player) {
    io::println("{}: power {}", &player.name, player.power());
}

pub proc retire(player: @Player) {
    defer @player.free();
    player.print();
}
```

`main.gruv`

```c
import player;
import alloc;

proc main() @Result<@i32, @AllocError> {
    let name = String::from("Ada")?;
    let hero = mut player::new(1, @name);
    defer (&output) {
        if output is Result::Err(_) {
            @hero.free();
        }
    }

    let backup = hero.clone()?;
    defer @backup.free();

    let view = &hero;
    view.print();
    release(view);

    hero.level_up();
    let title = String::from("Champion")?;
    hero.set_title(@title);

    backup.print();                 // still level 1
    @hero.retire();

    return Result::Ok(0);
}
```

## Open questions

- [ ] **C interop (later):** how do C block types map to C, how does `raw` convert results to safe values, and what are the rules for underscores, ownership and nullable pointers?
- [ ] **Heap pointers:** what is the final name of the allocator function, how does it report failure, and how is allocator origin retained?
- [ ] **Generics:** how does `&mut` work as a type argument? The V0 compiler takes `T` and `@T` only (`E0386` for a borrow or a frozen argument), so `Maybe<&String>` is not built.
- [ ] **Generics, bounds:** `<T has Clone>` is read and rejected (`E0390`). The abilities come first.
- [ ] **Generics, `has Copy`:** the V0 compiler grants `Copy` per template (`Pair<A, B> has Copy;`) and checks every instance, so `Maybe<i32>` is not `Copy`, where the spec has it `Copy` while `Maybe<String>` is not. The spec's per-instance rule needs a way to write it.
- [ ] **Generics, arguments:** `let a = Maybe::None;` has nothing to work `T` out from. The V0 compiler asks for it to be written (`E0387`). Where the arguments of `Maybe` and `Result` are written in the spec's examples, they are worked out from what is built.
- [ ] **Where `Maybe` and `Result` are written:** they are in the language. The V0 compiler reads a prelude of Gruv text inside the binary. Whether they live in a standard library file later is open.
- [ ] **`?`, `out`, handler blocks and `? (rest)`:** built for `Maybe` and `Result` with the defaults above (`book.md`, flags 50 to 55). Open: `? (rest)` after `is` and after a loop, narrowed enums, `?` on an enum of your own and on a borrow, a compatible error that is not the same type (conversion), a handler block in the header of a `while`, and a `?` in a deferred block that does not leave it.
- [ ] **Methods of `Maybe` and `Result`:** `.is_some()`, `.map` and the like need closures or ability bodies and are not built.
- [ ] **Closures:** how do captures and parameter modes follow the ownership rules?
- [ ] **Shared pointers (later):** handles, cloning, mutability, cycles, weak handles and atomic counts.
- [ ] **Threads (later):** the handle, joining and channel types in the standard library.
- [ ] **Loops:** what the `Iter` ability requires, including the type of `rest`, and how equal lengths are checked when looping over several collections.
- [ ] **Numbers:** overflow for operators other than `+` and their wrapping forms, division by zero, shifts, explicit conversions and the type of a literal.
- [ ] **Strings:** whether indexes count bytes or characters, what a slice through the middle of a UTF-8 character does, what type `'B'` is, and what `&mut name[0..3]` can do, since it can change bytes but not grow.
- [ ] **Abilities in the style of Rust's traits:** `==` on a struct is allowed through an ability, `Stats has Eq;`, and the same goes for ordering, hashing and the like. Decided in direction, and not built yet: the V0 compiler still rejects `==` on a struct. What are the abilities, which ones are generated, and what do they require of their fields?
- [ ] **Empty structs:** the direction is Rust's (a marker type is fine), but C has no empty struct, so the compiler would emit a hidden byte. The V0 compiler rejects it until then.
- [ ] **Borrows that live longer than a call:** the direction is that every borrow carries a tag for where its data lives (a stack scope, or the heap) and for how long. A borrow of data that may not live long enough is an error, since using it would be undefined behavior. Data on the heap, or in a scope that outlives the borrow, is fine. The details are in `trust-spec.md`'s keys, to be worked out in Phase 2.
- [ ] **Standard library shape:** `String`, `List`, `Maybe`, `Result`, maps and so on take their API from Rust's `std` where the ownership model allows it, with the `get` and `get_checked` naming from `trust-spec.md`.
- [ ] **`raw` in the standard library:** the owner of a `*c::void` (a `Box`), heap-tagged `&` views of its data, and which tags survive a raw function.
- [x] **`*c::void` copies:** a pointer is an owner and not `Copy` (`E0404`). Built, see the next question for what that costs.
- [ ] **Non-owning raw pointers:** the V0 compiler treats every pointer, `*T` as well as `@*T`, as an owner that has to be freed or leaked, so a raw function cannot hand out a pointer into memory it does not own. Is a second, non-owning pointer type wanted, and what tag does it carry?
- [ ] **`free` and `leak` as built-ins:** the V0 compiler reads `@x.free()` and `@x.leak()` as built-in methods (a user `free` in the type's module wins for explicit calls, and the generated cleanup of a struct that holds such a type is rejected, `E0409`). Should generated cleanup call a user `free`, and how does `leak` keep its pointer reachable for leak checkers (the V0 compiler stores it in a global list)?
- [ ] **Partial moves and replacing owners:** the V0 compiler rejects moving a field out of a struct and giving an owner a new value (`E0348`, `E0402`), so there is no way to take one field of a struct that is about to be freed or to swap two owners. What are the rules (a `replace`, tracking per field)?
- [ ] **`defer (&output)` and the variant:** the V0 compiler knows the variant of `output` only when the `return` builds a literal variant, so a cleanup that frees on `Err` only is rejected when the value was built earlier. `?` knows it (the value is the `Err` or the `None` at that exit). Does the language need a way to say it for a value built earlier (a narrowed `output`)?
- [ ] **Other pointer types:** `*T` for a Gruv type, such as `*Point` or `*i32`, and pointers to pointers.
- [ ] **Numbers written in Gruv:** the built-in numbers become Gruv types that wrap the `c::` ones, with their abilities (`Copy`, `Eq<T>`, `Add<T>`, `Into<T>`) written by hand. This needs abilities with type arguments and bodies, operators that call abilities, and a way for a literal to become an `i32`.
- [ ] **Ability bodies:** the parser and checker for `T has Ability<Args> { .. }`.
- [ ] **A language server for `raw` text:** forwarding to clangd through the generated file and its `#line` directives.
- [ ] **`str`:** a wrapper around `*c::char` with a length, in the style of Rust's `str`, and whether it later wraps a `&c::char` once borrows can live in a field.
- [ ] **Naming Gruv structs in `raw` text:** a struct is `gs_file__Name` in C. Is an alias for the current file's structs worth the risk of clashing with a header?
- [ ] **A conversion between Gruv numbers that can fail:** `try_into`, wrapping and saturating forms, which need `Maybe` and `Result`.
- [ ] **Borrowing a number mutably:** `&i32` works, and `&mut i32` is rejected until it is decided how to write through a borrow of a number (see the next question).
- [x] **`@` on bare types:** `@` is required, so a type is never written bare (`E0417`), for a number too. A type parameter is the exception. Open: a bare pointer (`*c::void`) is still allowed, until it is decided whether a non-owning pointer type exists and how it is written (see non-owning raw pointers).
- [ ] **A strict lint by default:** the direction (see `toolchain-spec.md`) is that `gruv lint` is strict out of the box, with no settings that loosen it, so code written by different people and models looks alike. `gruv fmt` and `gruv lint` are not built. Which rules are lints and which are errors, and whether any can be turned off, are open.
- [ ] **Methods and imports:** may you call `value.method()` when the file that defines the method is not imported? The V0 compiler requires the import.
- [ ] **Assigning through a `&mut` parameter:** `p = Point { .. }` could replace what `p` points at, or reseat `p`. The V0 compiler rejects both and asks for field assignment.
- [ ] **`func` and `proc` details:** `&mut` is left out of funcs for now, since owned-in and owned-out gives the same power. A func in a tag has to terminate, and how that is checked depends on how loops and recursion are. Which kind each ability function is, and whether a closure is a func or a proc, are open, and so is whether a func may take a proc as an argument. `main` has to be a `proc` for now. A panic is not an effect for now. See `trust-spec.md`.
- [ ] **Raw functions:** a raw function is trusted from both kinds of function, so it is the one way a func can have a side effect. The toolchain should count them and list the funcs that reach one.
- [ ] **Frozen data:** the V0 compiler passes a frozen value by its bare name, which is the one exception to "nothing is passed as a bare named value" and is a default taken for now (the other way is `.copy()`, which is a copy per use). Open: how generic code asks for pure data (`T has Pure`?), and how heap data is shared between threads (`Shared<T>`).
- [ ] **Pure data:** the V0 compiler works it out from the fields and counts a `c::` type as pure (a default, not decided). The spec does not say how a generic type is (`Maybe<u32>` is, `Maybe<String>` is not). The name is also close to the pure `func`, and "plain data", as in C, would avoid it.
- [ ] **Fixed-size arrays:** the spec has no array type, so a lookup table cannot be pure data yet. If one is written `[T; N]`, it looks like a split tag in brackets (`[P -> Q]`), although one comes before the type and the other after it.
- [ ] **Tags on types:** `Type[tags]` and `[in -> out]` replace the `ensure` and `after` of the earlier sketch. Open: what an empty exit part means, one bracket for facts and for where a borrow points, struct-level rules, and type aliases. See `trust-spec.md`.
- [ ] **Variants with several values:** the V0 compiler takes `Rect(f32, f32)`, bound by position, and the spec shows only one value.
- [ ] **`match` without a catch-all:** every variant has to be named once. Whether a `_` arm exists, and how it relates to `? (rest)`, is open (see C6).
- [ ] **`match` as a statement:** whether a `match` can give a value, and what an arm may be without braces.
- [ ] **What a `match` looks at:** a variable or field with `&` or `@`, or a borrow or frozen value passed in. `&mut`, `@mut` and a call result are not built.
- [ ] **Moving a value that a `match` borrows:** an error inside the arms for now, until borrows can last.
- [ ] **`if @value is ..`:** consumes `value` on both branches until `? (rest)` exists.
- [ ] **Who can build an enum:** a `pub enum` is open, with no private variant data, and `==` on an enum is rejected until abilities (`has Eq`) exist.
- [ ] **Naming checks:** see "Still to check" in `toolchain-spec.md` (GitHub extension list, `gruv` command, registries, domains, trademarks).
