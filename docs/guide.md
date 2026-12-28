# Gruv guide

A tour of the language. Gruv is a draft, so everything here may change. The [language spec](../language-spec.md) is the source of truth, and where this guide disagrees with it, the spec wins. Source files use the `.gruv` extension.

## Contents

1. [Overview](#overview)
2. [Primitive types](#primitive-types)
3. [Modules and visibility](#modules-and-visibility)
4. [Structs and pure data](#structs-and-pure-data)
5. [Ownership and borrowing](#ownership-and-borrowing)
6. [Mutability](#mutability)
7. [Lifetimes](#lifetimes)
8. [Changing owned data through `&mut`](#changing-owned-data-through-mut)
9. [Memory and allocators](#memory-and-allocators)
10. [Functions and methods](#functions-and-methods)
11. [Abilities](#abilities)
12. [Generics](#generics)
13. [Enums, `Maybe` and `Result`](#enums-maybe-and-result)
14. [The `?` operator](#the--operator)
15. [`defer`](#defer)
16. [Loops](#loops)
17. [Strings](#strings)
18. [Threads and frozen data](#threads-and-frozen-data)
19. [C interop](#c-interop)
20. [How it compiles to C](#how-it-compiles-to-c)
21. [The toolchain](#the-toolchain)
22. [Open questions](#open-questions)

## Overview

gruv is a modern subset of C with additions, and it compiles to C23. It is not source-compatible with C. Its principles:

- **Visible intent.** `&` lends, `@` gives and `mut` grants write access. Nothing is silently copied or cloned.
- **Ownership manages lifetimes, not exclusive mutation.** Within a thread, several mutable borrows may coexist.
- **Explicit cleanup.** There is no RAII or automatic free at scope end. The optional `Shared<T>` is the one exception.
- **One mental model.** Stack and heap values follow the same ownership and borrowing rules.
- **No null in safe values.** Absence is `Maybe<T>`.
- **Trust with visible limits.** You manage memory and the compiler checks it. Unchecked work is marked `raw`.

## Primitive types

- Unsigned integers: `u8` `u16` `u32` `u64` `usize`
- Signed integers: `i8` `i16` `i32` `i64` `isize`
- Floats: `f32` `f64`
- Booleans: `bool`

There are no implicit conversions between them. `+` panics on overflow unless it is proven to fit, and `+%` wraps.

## Modules and visibility

Each file is a namespace, accessed with `::`, as in `fs::open`. Everything is private to its file unless marked `pub`.

```c
import io;
import player;

player::new(1, @name);
```

A file uses another by importing it, as in `import player;`, and then calls its `pub` procs as `player::level_up(3)`. File names are lowercase letters, digits and single underscores.

## Structs and pure data

Struct fields are private to the defining file. `open struct` exposes all fields to code that can see the type, which suits plain data structs. Field `mut` still limits changes.

Every field states what it holds: `@T` is owned, while `&T` and `&mut T` are borrowed. A struct holding a borrow cannot outlive what it borrows.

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

A struct is made with a literal that names every field once, as in `Stats { level: 1, strength: 10 }`, and another file's struct is named `player::Stats`. Struct names start with an uppercase letter, and a struct needs at least one field. In the header of an `if` or `while` a literal needs parentheses. A literal can only be written where all fields are visible, so a struct that isn't `open` is made by a `pub` function of its own file.

**Pure data** is stored entirely by value, with no owned heap memory, resources or cleanup duty. It needs no `free`. Numbers, `bool`, enums of pure data and structs whose fields are all pure data are pure data, with nothing to opt into. A pointer or a borrow in a field makes a struct not pure. Only pure data may have `Copy`, and it must opt in with `has Copy`. Only pure data can be frozen. The V0 compiler rejects `has Copy` on a struct that holds a pointer (`E0370`), and counts a `c::` type as pure data for now.

## Ownership and borrowing

Every written type says how its value is held: `@u32` for an owned one, `&User` for a borrow, `#Config` for a frozen one. This goes for numbers too (`let mut at: @usize = 0;`), and a bare type is an error (`E0417`). The only types that are written bare are a type parameter, which stands for a whole written type (`a: T`), and a pointer for now (`*c::void`). The mark is there so a reader, human or model, never has to know a default.

Nothing is passed as a bare named value. Code passes a borrow, moves ownership or passes a fresh value, such as a literal or a function result.

| Written | Meaning | Requires |
| --- | --- | --- |
| `&user` | Read-only borrow | |
| `&mut user` | Writable borrow | Write access |
| `@user` | Move ownership | Ownership |
| `@mut user` | Move ownership and request write access | Ownership |
| `#user` | Freeze, consuming the owner; gives `#User` | Ownership, no live borrows and pure data |
| `stats.copy()` | New owned copy; cannot fail | `has Copy` |
| `user.clone()?` | New owned deep clone; may fail | `has Clone` |

Numbers follow the same rule: pass `@id` to give it away or `id.copy()` to keep it. `.copy()` turns a `@T` or a `&T` into a new `@T` for any `T` that has `Copy`, so on a `&i32` it reads through the borrow. Operators read in place and need neither: `a + b`, `a < b` and `if ready` work on variables, fields and borrows as they are.

```c
let user = User::new();       // owner, read-only
let other = @mut user;        // user is moved
let writer = &mut other;
let view = &writer;           // read-only, still one level
let bad = &mut view;          // error: cannot gain mut
```

**There are no borrows of borrows.** A borrow refers to a value and carries what it may do. `&` of any borrow gives a read-only borrow of the same value. `&mut` of a mutable borrow refers to the same value, and on a read-only borrow it is an error.

## Mutability

- Everything is immutable by default.
- `let mut a` allows `a` to be reassigned. `let a = mut User::new()` makes the new value writable.
- An owner can gain write access unless the value is frozen. A borrower cannot upgrade a read-only borrow.
- Writing a field needs write access to the struct and `mut` on the field.
- A read-only borrow does not freeze a value. Other mutable borrows may change it.

## Lifetimes

- A borrow ends after its last use. `release(view)` ends it explicitly, generates no code and forbids later use of `view`.
- A value cannot be moved or freed while it, or anything inside it, is borrowed.
- A moved variable cannot be used. The language server shows where it moved.

## Changing owned data through `&mut`

A mutable borrow of a struct gives indirect ownership of the data inside it. Through `&mut`, code may replace it, reallocate it, change an enum variant, or move out and free fields. It cannot move or free the borrowed struct itself. A moved or freed field must be restored before the function returns, exits early or makes any access that could reach it.

`swap` is a byte-for-byte swap of two values of the same type. `replace` is a `Maybe` function that wraps `swap`: it puts in a new `Maybe` and returns the old one.

```c
proc set_title(player: &mut Player, title: @String) {
    let old = player.title.replace(Maybe::Some(@title));
    @old.free();
}
```

A call taking `&mut` cannot keep borrows into that value's owned contents alive across it:

```c
let old_title = &player.title?;
player.set_title(@title);
old_title.print();      // error: the old text may be freed
```

Failed consuming operations panic for now. A panic stops the program without running `defer` actions.

## Memory and allocators

**Every owner must be freed, moved or intentionally leaked on every path.** Otherwise compilation fails. Pure data needs none of these.

- `free` consumes its value, as in `@x.free()`. It releases what `x` owns, and its heap storage if it has any. It does not free stack storage.
- The compiler generates recursive cleanup. A defining file may customize it, for example to close a file.
- Old owned values must be freed or moved before being overwritten.
- `leak` gives up the duty to free. Borrowed memory must still stay valid.

| Pointer type | Meaning |
| --- | --- |
| `@*T` | Owned heap pointer: checked and explicitly freed |
| `*T` | Raw pointer for manual memory management, used in `raw` code |
| `Shared<T>` | Optional reference-counted ownership with automatic release (not a current focus) |

There is no `Box`. Pointers mostly live inside data structures such as a `List<T>`, which needs custom cleanup that frees its elements and then its buffer.

**Allocators** implement an `Allocator` ability. `alloc::global` is the default, a thread-safe wrapper around the C library's `malloc`, `realloc` and `free`.

```c
let a = user.clone()?;             // global heap
let b = user.clone(&mut arena)?;   // custom allocator
```

Memory returns to the allocator it came from, and a chosen allocator is passed to every nested allocation. Arena values cannot outlive the arena. Custom allocators are a lower implementation priority.

## Functions and methods

A function is a `func` or a `proc`. **A `func` has no side effects, and a `proc` may have any.** The V0 compiler checks the call rule and the `&mut` rule below.

```c
func power(user: &User) @u32
func new(name: @String) @User
proc inspect(user: &User)
proc update(user: &mut User)
proc store(user: @User)
```

A `func` calls only other funcs and `raw` functions, takes `@`, `@mut` and `&` parameters but no `&mut`, cannot allocate and reads no mutable global state (the V0 compiler checks the calls and the `&mut`, since nothing allocates or has global state yet). It can still change an owned value it was given and hand it back, which counts as pure because the caller can no longer see the old one. A func that needs room is given it: a string that arrives with enough capacity leaves with the text written in it. A `proc` can do anything, including IO and allocation, so procs allocate and funcs compute. A `func` can be used where a `proc` is expected, but not the other way. The keyword is always written, never inferred.

What the compiler knows about a value is written after its type in brackets, as in `@u8[<= 64]`, and `[P -> Q]` says that P holds at the call and Q at the return. This is a proposal, described in [`trust-spec.md`](../trust-spec.md).

A function whose first parameter is a type from its own file can use dot syntax.

- `user.update()` adds the receiver's borrow automatically. It still requires write access.
- `user::update(&mut user)` is the explicit form.
- A consuming method must be visible at the call, as in `@file.close()`.

## Abilities

An `ability` is a set of required functions. A type opts in explicitly with `has`. A matching function name is not enough.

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

`has Ability;` asks for the generated implementation, and is an error if one can't be generated. `has Ability { }` supplies your own.

`.copy()` needs `has Copy`, is only for pure data and cannot fail. `.clone()` needs `has Clone`, may allocate, and returns a `Result`. Files, locks and similar resources need their own definition of cloning, or none.

## Generics

Generics use `<T>`, and bounds use `has`. A plain `T` takes the argument's actual mode, but the body can rely only on what the signature guarantees.

| Parameter | Accepts | Body can |
| --- | --- | --- |
| `a: T` | Any mode, including `&`, `&mut`, `@`, `@mut` and `#` | Read it and pass it on |
| `a: mut T` | `&mut` or `@mut` | Also write to it |
| `a: @T` | Ownership | Move, free or leak it |
| `a: &T` | A borrow | Read it and pass the borrow around freely |

A plain `T` or `mut T` might be owned, so the body must pass it on exactly once on every path. To use a value freely without taking ownership, require `&T`.

```c
proc some<T>(a: T) Maybe<T> {
    return Maybe::Some(a);
}

let x = some(&name);         // Maybe<&String>, you keep name
let y = some(@name);         // Maybe<@String>, name is consumed

proc duplicate<T has Clone>(value: &T) @Result<@T, @AllocError> {
    return value.clone();
}
```

Multiple bounds use `+`, as in `<T has Clone + Print>`. Generic code is checked at its definition and monomorphized when compiled.

The V0 compiler has generic structs, enums and procs (`struct Pair<A, B>`, `enum Opt<T>`, `proc keep<T>(a: T) T`), with the arguments worked out from what is built, from the expected type and from the arguments of a call, and `Maybe<T>` and `Result<T, E>` as ordinary enums that need no import. A type argument is `T` or `@T`, bounds (`has Clone`) are not built, and `?`, `out` and the methods of `Maybe` and `Result` are not either. `examples/generics.gruv` shows what is built.

Closures use Rust's syntax, such as `|x| x + 1`. How captures follow the ownership rules is still open, and the first version of `.map` takes closures that capture nothing.

## Enums, `Maybe` and `Result`

Variants can hold data and are always qualified, both when creating and matching them. `Maybe<T>` is `Maybe::Some` or `Maybe::None`. `Result<T, E>` is `Result::Ok` or `Result::Err`.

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

Matching `&value` borrows its contents, and matching `@value` consumes it. In the V0 compiler `match` names every variant once, with no catch-all arm, and an arm is a block or one statement followed by a comma (`Shape::Empty => return 0,`). A variant can hold several values, `Rect(f32, f32)`, bound by position, and `_` takes one without naming it. What is looked into is a variable or a field, written `&value` or `@value`, or a borrow that was passed in, and `&mut` waits. While the arms of a borrowing `match` run, the variable cannot be moved or written to. `if @value is ..` consumes `value` on both branches. `enum`, `match` and `if ... is` are in `examples/shapes.gruv`; `Maybe` and `Result` are built as generic enums, matched like any other (`Maybe::Some(n)`), and `?` is not. The spec gives `Maybe` the methods `.is_some()`, `.is_none()` and `.map`, and `Result` `.is_ok()`, `.is_err()` and `.map`, which are not built either.

## The `?` operator

`?` alone passes failure up. `? { }` handles it in your own block. Both work on `Maybe` and `Result`, and neither asserts or crashes.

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

A handler block must either `out` a value matching what success would give, or leave the current path with `return`, `break` or `continue`. There is no ternary operator and no postfix `!`.

The V0 compiler builds `?` and handler blocks for `Maybe` and `Result`, in the proc that returns the same kind with the same error type (nothing is converted, `E0411`). A `?` is an exit like `return`, so the owners still held have to be freed, moved or leaked, and the `defer`s run. A `?` after an owner built earlier in the same expression is `E0412`. In a handler block `? (error) { .. }` binds the failure, which the block owns. Not built: `? (rest)` after `is` and after a loop, narrowed enums, `?` on an enum of your own and `&x?` (`book.md`, flags 43 and 50 to 55).

`? (rest)` before a handler block binds what is left after excluding the checked variant:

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

If one variant with data remains, `rest` is its data. If several remain, `rest` is a narrowed enum, and `match` only needs to cover those variants.

## `defer`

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

Deferred actions run in reverse order, only if execution reached them. `return` and `?` cannot leave a deferred block. `defer (&output)` is only allowed in a function's outermost scope.

## Loops

Loops take inspiration from Zig. Pass `&` to read each item, `&mut` to change it and `@` to take it.

```c
for (&players) |p| {
    p.print();
}

for (&mut players) |p| {
    p.hp = 100;
}

for (@players) |p| {            // players is consumed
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

Changing a list in a way that invalidates its items, such as a `push`, is an error while you loop over it. Leaving a loop over `@` early with `break`, `return` or `?` is an error if what you never reached needs freeing. For a `break`, add `? (rest)` after the loop to receive it. The block runs only if the loop is left with `break`; for now `return` and `?` don't go through it.

```c
for (@numbers) |n| {
    if n == 0 {
        break;
    }
}? (rest) {
    @rest.free();       // the items not reached, and the list's buffer
}
```

`while` can take an expression that runs after each pass:

```c
while i < n : (i += 1) {
    step();
}
```

Loops can be labeled:

```c
outer: for (&rows) |row| {
    for (&row) |cell| {
        if done(cell) {
            break :outer;
        }
    }
}
```

Your own types work with `for` by having the `Iter` ability, as in `Tree has Iter { ... }`.

## Strings

There is one string type: `@String` owns its text and `&String` points at some. Literals are `&String`, and a slice is a borrow, so it sees changes to the text.

```c
let name = mut String::from("Ada Lovelace")?;
let first = &name[0..3];    // "Ada"

name[0] = 'B';
io::println(first);         // "Bda"
```

A slice stays valid for as long as its range exists: `push` keeps it, `clear` invalidates it, and `pop` invalidates it unless the range is proven to survive.

## Threads and frozen data

**A thread cannot use data that another thread may change.** A read-only borrow alone is not enough, since someone else may hold `&mut`.

- A thread owns the data it changes.
- Data shared between threads must be frozen. Only pure data can be frozen for now.
- Channels, modeled on Go's, move owned values between threads.

Threads start with `std::thread::spawn()`. The standard library details will be designed later.

`#T` is a frozen value. Only an owned value of pure data can be frozen, and `#a` consumes it. A borrow has to become an owner first, with `.copy()` or `.clone()?`. A frozen value cannot change and has nothing to free, so it is passed by its name, as often as you like, and there is no frozen borrow. There is no thawing: to change one, make a copy with `.copy()`.

```c
let config = #config_data;    // #Config, and config_data is gone
start_worker(config);
start_worker(config);
```

Since it cannot change, each thread can hold its own copy or share one, and reads need no lock and no atomic. Freezing data that owns heap memory is not decided. Not built yet.

## C interop

`raw` is how Gruv reaches C, and it exists to port the C standard library: `malloc`, `free`, `write` and the rest get wrapped once, and strings, lists and maps are then plain Gruv on top. It is only allowed at the top of a file.

```c
raw {
    #include <stdio.h>
}

raw print(text: &c::char) {
    fputs(text, stdout);
}

proc main() {
    print("Hello, World\n");
}
```

- `raw { .. }` is copied into the generated C file as it is. Nothing is included for you.
- A named `raw` has a Gruv signature and a C body, and is called like any function. Moves and borrows are checked at the call. `@T` is a value in C, `&T` is a `const T *` and `&mut T` is a `T *`.
- **The signature is trusted.** `&` promises that C only reads, and `@` that it takes ownership. A raw function can be called from a `func` too, and nothing checks that it has no side effects, so like `unsafe` in Rust it is the first place to look when something breaks.
- **The `c` namespace uses C's own names**: `c::char`, `c::int32_t`, `c::size_t`, `c::double`. C's `int` and `long` are not there, because their size depends on the target, and naming one is an error. These types are not numbers: you can hold, pass and return them, and nothing else.
- **`*c::void` is a raw pointer** (`void *`), and `*c::char` and the other `c::` types work the same. A pointer can be held (in a variable or a field), passed and returned, and only raw code looks at what it points to. In the V0 compiler every pointer owns what it points to: it is moved with `@`, lent to a raw function as `&*c::void` (a `void * const *` in C) and has to be freed or leaked, and `.copy()` on one is `E0404`. `&` is a different thing: a checked borrow.
- **A string literal is a `&c::char`** that lives for the whole program. It can go to a parameter that takes one, or be kept with `let`.
- **Short struct names.** In a file with a `raw` item, the structs of the file are also named without their prefix in C, so raw text writes `Point`. A clash with a header's name is a C error.
- **Errors point at the `.gruv` line** of the raw text, through `#line` directives.
- Gruv's numbers are the exact-width C types (`i32` is `int32_t`). The plan is for them to be written in Gruv on top of the `c::` types.

## How it compiles to C

Ownership and lifetimes exist only as compile-time rules, and the output is ordinary C23.

| gruv type | C type |
| --- | --- |
| `&User` | `const User *` |
| `&mut User` | `User *` |
| `@User` | `User` |
| `@*User` and `*User` | `User *` |
| `#User` | `User`, or `const User *` |

The compiler emits explicit C types rather than `auto`, inserts `defer` actions at the relevant exits, never marks pointers `restrict`, and monomorphizes generics. This avoids runtime dispatch but can increase code size.

## The toolchain

Everything is driven by one command, `gruv`. Names can be themed, but commands stay obvious: nobody should need to learn mining terms to build a project. The full draft is in [`toolchain-spec.md`](../toolchain-spec.md).

```sh
gruv new      # create a new ore
gruv add json # add a dependency
gruv build    # compile
gruv run      # build and run
gruv test     # run tests
gruv fmt      # format code
gruv lint     # lint code
gruv tree     # show the dependency tree of ores
gruv dep      # show how modules import and use each other (proposed)
```

`gruv lint` is meant to be strict by default, with one way to format and no settings that loosen it, so code written by different people and models looks alike. Neither `gruv fmt` nor `gruv lint` is built yet (see the toolchain spec).

An ore is a package. Any repository with a `build.gruv` is one, as in Go: there is no publish step, and a version is a git tag. None of this is built yet, and the draft's details are in [`toolchain-spec.md`](../toolchain-spec.md). The proposed layout:

```text
json/
  build.gruv     # what the ore is: name, entry point, dependencies
  ore.toml       # resolved versions, checksums and trust
  gruv.toml      # the repository's rules
  src/
    main.gruv
    parser.gruv  # accessed as parser::
```

`build.gruv` has two phases. A `func` describes the ore and is always safe to run. A `proc` that builds, fetches or generates things runs only for an ore you have trusted in your `ore.toml`. An ore you have not trusted can only describe itself.

| Concept | Name |
| --- | --- |
| Package | ore |
| Package index (optional, proposed) | the Lode |
| Workspace (several ores in one repository, proposed) | mine |
| Dependency tree | veins |
| Local cache | stockpile |
| Compiler | smelter |
| Language server | lamp |
| Formatter | polish |
| Linter | assay |
| Module | module (each file is a namespace) |

### Using Gruv from a coding agent

Gruv is new, so a coding agent has not learned it. `gruv mcp` serves the compiler to agents over the [Model Context Protocol](https://modelcontextprotocol.io), on standard input and output. Register it with Claude Code:

```sh
claude mcp add gruv -- gruv mcp
```

Or in any client's configuration:

```json
{ "mcpServers": { "gruv": { "command": "gruv", "args": ["mcp"] } } }
```

The server tells the agent to call `learn` first. The tools are built so far:

| Tool | Command | Takes | Gives |
| --- | --- | --- | --- |
| `learn` | `gruv learn [TOPIC]` | `topic` (optional) | A short primer for someone who knows Rust and C, or one chapter of the book with examples |
| `search` | `gruv search WORDS` | `query` | The best matching paragraphs of the book and error codes |
| `check` | `gruv check [--json] FILE` | `source`, `imports`, `name`, or `path` | Every error as data: code, message, place, and where a moved value moved |
| `explain` | `gruv explain CODE` | `code` | What an error code means, a wrong program and the same program fixed |
| `c` | `gruv c [--json] [--lines A-B \| --item NAME] FILE` | as `check`, and `lines` or `item` | The C for the file, some lines or one item, with a `// from file.gruv:LINES` line and the Gruv and C line ranges of each part; the errors of `check` and no C if the program has any |
| `signature` | `gruv signature FILE [NAME]` | `source` or `path`, `imports`, `module`, and `name` (optional) | How each proc takes its parameters (`@`, `@mut`, `&`, `&mut`), its return type, `pub`, `raw`, its file and line, and the fields, `open` and `has Copy` of each struct |
| `diff` | `gruv diff [--json] OLD NEW` | `old` and `new`, each `{source, imports, name}`, or `old_path` and `new_path` | What a change did to the guarantees: a list of changes, each with a `kind`, the `item` as `module::name`, the `file`, the `line` and a `detail`. The kinds are `raw_added`, `raw_removed`, `copy_added`, `copy_removed`, `func_became_proc`, `proc_became_func`, `freeze_added`, `freeze_removed`, `leak_added`, `leak_removed`, `try_added`, `try_removed`, `param_changed`, `signature_changed`, `item_added`, `item_removed` and `visibility_changed`. Empty for code that only changed in layout or comments; the errors of `check` and no diff if either program has any |
| `inspect` | `gruv inspect FILE LINE[:COL]` or `gruv inspect FILE --name X` | as `signature`, and `line` with `column`, or `name` | At a line: each variable in scope with its type, how it is held, where it is declared, whether it is moved before and after the statement (on every path, some path or none) and where, and its last use. For a name: the variable, or the proc with what it calls and what calls it, or the struct with its fields and abilities |

What `learn` teaches is what the compiler does today, from the book built into the binary, which is less than this guide describes. `inspect` says what is still due for an owner (`due` and `due_after`: no, on some path or on every path, with its last use) and how it was given up (`disposal`: moved, freed or leaked). `diff` reports a body that gains or loses a `.leak()` as `leak_added` or `leak_removed`. The design is in [`toolchain-spec.md`](../toolchain-spec.md).

### Using Gruv from an editor

`gruv lsp` is a language server (the lamp) for editors, over the [Language Server Protocol](https://microsoft.github.io/language-server-protocol/) on standard input and output. It shows the errors of `gruv check` with their codes as you type, hover on a proc, struct, variable or parameter, and go to definition, also across files (`player::spawn`). Completion is not built. [`editors/lsp.md`](../editors/lsp.md) has the setup for wend, and the command and arguments (`gruv lsp`) for any other editor.

## Open questions

These are undecided. See the spec for the current list.

- C interop: type mapping, how `raw` converts results to safe values, and rules for underscores, ownership and nullable pointers.
- Heap pointers: the allocator function's final name, how it reports failure, and how allocator origin is retained.
- Generics: how `&mut` works as a type argument, bounds, and `has Copy` for one instance and not another. The V0 compiler takes `T` and `@T` as arguments.
- Closures: how captures and parameter modes follow ownership.
- Shared pointers and threads: handles, joining and channel types.
- Naming checks: GitHub's extension list, whether `gruv` is taken, registries, domains and trademarks.
- Abilities with type arguments and bodies, as in `i32 has Eq<i32> { .. }`, which the built-in numbers will use.
- Structs: which abilities exist (`has Eq` and friends, in the style of Rust's traits), and how an empty struct is made.
- Borrows that live longer than a call, with tags for where the data lives and how long.
- `func` and `proc`: `&mut` in a func, how a func in a tag is known to terminate, and which kind each ability function and closure is.
- Frozen data: how generic code asks for pure data, and how heap data is shared between threads. The V0 compiler has `#a` and `#T` for pure data, and no threads.
- Fixed-size arrays, which the spec does not have yet, so a lookup table cannot be pure data.
- Tags on types: `Type[tags]` and `[in -> out]`, and what an empty exit part means.
- Mines: how a mine's manifest is structured and how its ores depend on each other.
