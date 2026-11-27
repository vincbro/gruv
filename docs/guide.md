# Gruv guide

A tour of the language. Gruv is a draft, so everything here may change. The [language spec](../language-spec.md) is the source of truth, and where this guide disagrees with it, the spec wins. Source files use the `.gruv` extension.

## Contents

1. [Overview](#overview)
2. [Modules and visibility](#modules-and-visibility)
3. [Structs and pure data](#structs-and-pure-data)
4. [Ownership and borrowing](#ownership-and-borrowing)
5. [Mutability](#mutability)
6. [Lifetimes](#lifetimes)
7. [Changing owned data through `&mut`](#changing-owned-data-through-mut)
8. [Memory and allocators](#memory-and-allocators)
9. [Functions and methods](#functions-and-methods)
10. [Abilities](#abilities)
11. [Generics](#generics)
12. [Enums, `Maybe` and `Fate`](#enums-maybe-and-fate)
13. [The `?` operator](#the--operator)
14. [`defer`](#defer)
15. [Threads and frozen data](#threads-and-frozen-data)
16. [C interop](#c-interop)
17. [How it compiles to C](#how-it-compiles-to-c)
18. [The toolchain](#the-toolchain)
19. [Open questions](#open-questions)

## Overview

gruv is a modern subset of C with additions, and it compiles to C23. It is not source-compatible with C. Its principles:

- **Visible intent.** `&` lends, `@` gives and `mut` grants write access. Nothing is silently copied or cloned.
- **Ownership manages lifetimes, not exclusive mutation.** Within a thread, several mutable borrows may coexist.
- **Explicit cleanup.** There is no RAII or automatic free at scope end. The optional `Shared<T>` is the one exception.
- **One mental model.** Stack and heap values follow the same ownership and borrowing rules.
- **No null in safe values.** Absence is `Maybe<T>`.
- **Trust with visible limits.** You manage memory and the compiler checks it. Unchecked work is marked `raw`.

## Modules and visibility

Each file is a namespace, accessed with `::`, as in `fs::open`. Everything is private to its file unless marked `pub`.

```c
import io;
import player;

player::new(1, @name);
```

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

**Pure data** is stored entirely by value, with no owned heap memory, resources or cleanup duty. It needs no `free`. Only pure data may have `Copy`, and it must opt in with `has Copy`.

## Ownership and borrowing

Nothing is passed as a bare named value. Code passes a borrow, moves ownership or passes a fresh value, such as a literal or a function result.

| Written | Meaning | Requires |
| --- | --- | --- |
| `&user` | Read-only borrow | |
| `&mut user` | Writable borrow | Write access |
| `@user` | Move ownership | Ownership |
| `@mut user` | Move ownership and request write access | Ownership |
| `#@user` | Freeze, consuming the owner; gives `@#User` | Ownership and no live borrows |
| `&#user` | Borrow a frozen value; gives `&#User` | A frozen value |
| `stats.copy()` | New owned copy; cannot fail | `has Copy` |
| `user.clone()?` | New owned deep clone; may fail | `has Clone` |

Numbers follow the same rule: pass `@id` to give it away or `id.copy()` to keep it.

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
- An owner can gain write access unless the value is frozen for threads. A borrower cannot upgrade a read-only borrow.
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
func set_title(player: &mut Player, title: @String) {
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

```c
func inspect(user: &User)
func update(user: &mut User)
func store(user: @User)
func new(name: @String) @User
```

A function whose first parameter is a type from its own file can use dot syntax.

- `user.update()` adds the receiver's borrow automatically. It still requires write access.
- `user::update(&mut user)` is the explicit form.
- A consuming method must be visible at the call, as in `@file.close()`.

## Abilities

An `ability` is a set of required functions. A type opts in explicitly with `has`. A matching function name is not enough.

```c
ability Clone {
    func clone(self: &Self, alloc: &mut Allocator = alloc::global)
        @Fate<@Self, @AllocError>
}

Stats has Copy;       // generated implementation
User has Clone;       // generated implementation

File has Close {
    // your implementation of the required functions
}
```

`has Ability;` asks for the generated implementation, and is an error if one can't be generated. `has Ability { }` supplies your own.

`.copy()` needs `has Copy`, is only for pure data and cannot fail. `.clone()` needs `has Clone`, may allocate, and returns a `Fate`. Files, locks and similar resources need their own definition of cloning, or none.

## Generics

Generics use `<T>`, and bounds use `has`. A plain `T` takes the argument's actual mode, but the body can rely only on what the signature guarantees.

| Parameter | Accepts | Body can |
| --- | --- | --- |
| `a: T` | Any mode, including `&`, `&mut`, `@`, `@mut`, `&#` and `@#` | Read it and pass it on |
| `a: mut T` | `&mut` or `@mut` | Also write to it |
| `a: @T` | Ownership | Move, free or leak it |
| `a: &T` | A borrow | Read it and pass the borrow around freely |

A plain `T` or `mut T` might be owned, so the body must pass it on exactly once on every path. To use a value freely without taking ownership, require `&T`.

```c
func some<T>(a: T) Maybe<T> {
    return Maybe::Some(a);
}

let x = some(&name);         // Maybe<&String>, you keep name
let y = some(@name);         // Maybe<@String>, name is consumed

func duplicate<T has Clone>(value: &T) @Fate<@T, @AllocError> {
    return value.clone();
}
```

Multiple bounds use `+`, as in `<T has Clone + Print>`. Generic code is checked at its definition and monomorphized when compiled.

Closures use Rust's syntax, such as `|x| x + 1`. How captures follow the ownership rules is still open, and the first version of `.map` takes closures that capture nothing.

## Enums, `Maybe` and `Fate`

Variants can hold data and are always qualified, both when creating and matching them. `Maybe<T>` is `Maybe::Some` or `Maybe::None`. `Fate<T, E>` is `Fate::Ok` or `Fate::Err`.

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
    Fate::Ok(file) => file.print(),
    Fate::Err(error) => error.print(),
}
```

Matching `&value` borrows its contents, and matching `@value` consumes it. `Maybe` has `.is_some()`, `.is_none()` and `.map`; `Fate` has `.is_ok()`, `.is_err()` and `.map`.

## The `?` operator

`?` alone passes failure up. `? { }` handles it in your own block. Both work on `Maybe` and `Fate`, and neither asserts or crashes.

```c
let boss = &user.manager?;          // pass failure up

let port = config.port()? {
    out 8080;                       // becomes port
};

let backup = hero.clone()? (error) {
    error.print();
    return Fate::Err(@error);       // leaves the function
};
```

A handler block must either `out` a value matching what success would give, or leave the current path with `return`, `break` or `continue`. There is no ternary operator and no postfix `!`.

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
func copy_both(a: &User, b: &User) @Fate<@Pair<@User>, @AllocError> {
    let x = a.clone()?;
    defer (&output) {
        if output is Fate::Err(_) {
            @x.free();
        }
    }
    let y = b.clone()?;
    return Fate::Ok(Pair<@User> { first: @x, second: @y });
}
```

Deferred actions run in reverse order, only if execution reached them. `return` and `?` cannot leave a deferred block. `defer (&output)` is only allowed in a function's outermost scope.

## Threads and frozen data

**A thread cannot use data that another thread may change.** A read-only borrow alone is not enough, since someone else may hold `&mut`.

- A thread owns the data it changes.
- Data shared between threads must be frozen.
- Channels, modeled on Go's, move owned values between threads.

Threads start with `std::thread::spawn()`. The standard library details will be designed later.

`@#T` is a frozen owner and `&#T` is a frozen borrow. Freezing consumes the owner and needs no live borrows. There is no thawing.

```c
let config = #@config_data;   // @#Config
start_worker(&#config);       // &#Config
start_worker(&#config);

// after both workers finish
@config.free();
```

## C interop

`import c;` gives access to C under the `c` namespace. Direct C calls require `raw`.

`raw` is still gruv. It permits unchecked operations, such as raw pointers and direct C calls, while ownership, borrowing and `defer` are otherwise checked as usual.

```c
raw {
    c::stdio::puts(text_ptr);
}
```

A `c` block holds real C with listed inputs and at most one typed result. It must sit inside a `raw` block, and the language compiler doesn't check its body.

```c
let a = raw {
    let result = c(@len) @u32 {
        return MY_C_MACRO(len);
    };
    out @result;
};
```

**The signature is trusted.** `&` promises that C only borrows, `@` that it takes ownership, and an `@T` result that the caller receives ownership. The C code must uphold this.

## How it compiles to C

Ownership and lifetimes exist only as compile-time rules, and the output is ordinary C23.

| gruv type | C type |
| --- | --- |
| `&User` | `const User *` |
| `&mut User` | `User *` |
| `@User` | `User` |
| `@*User` and `*User` | `User *` |
| `@#User` and `&#User` | `User` and `const User *` |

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
gruv tree     # show the dependency tree
```

An ore is a package. Its layout:

```text
json/
  ore.toml       # name, version, dependencies
  ore.lock       # exact resolved versions
  src/
    main.gruv
    parser.gruv  # accessed as parser::
```

| Concept | Name |
| --- | --- |
| Package | ore |
| Package registry | the Lode |
| Workspace (several ores in one repository, proposed) | mine |
| Dependency tree | veins |
| Local cache | stockpile |
| Compiler | smelter |
| Language server | lamp |
| Formatter | polish |
| Linter | assay |
| Module | module (each file is a namespace) |

## Open questions

These are undecided. See the spec for the current list.

- C interop: type mapping, how `raw` converts results to safe values, and rules for underscores, ownership and nullable pointers.
- Heap pointers: the allocator function's final name, how it reports failure, and how allocator origin is retained.
- Generics: how `&mut` works as a type argument.
- Closures: how captures and parameter modes follow ownership.
- Shared pointers and threads: handles, joining and channel types.
- Naming checks: GitHub's extension list, whether `gruv` is taken, registries, domains and trademarks.
- Mines: how a mine's manifest is structured and how its ores depend on each other.
