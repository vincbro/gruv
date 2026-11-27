# Language specification (draft)

2026-11-27 · Vincent Brodin

## Goals and principles

The language is a modern subset of C with additions. It compiles to C23 and focuses on performance. The language is called Gruv, source files use the `.gruv` extension and the toolchain command is `gruv`. See `toolchain-spec.md`.

- **Visible intent:** `&` lends, `@` gives and `mut` grants write access. Nothing is silently copied or cloned. Verbosity is acceptable when it makes a snippet easier to understand.
- **Ownership manages lifetimes, not exclusive mutation:** within a thread, several mutable borrows may coexist.
- **Explicit cleanup:** there is no RAII or automatic free at scope end. The optional `Shared<T>` is the one exception.
- **One mental model:** stack and heap values follow the same ownership and borrowing rules.
- **No null in safe values:** absence is expressed with `Maybe<T>`.
- **Trust with visible limits:** the developer manages memory and the compiler checks it. Unchecked work is marked `raw`. Rust remains the stronger choice for safety.

## Modules, visibility and structs

Each file is a namespace, accessed with `::`, as in `fs::open`. Everything is private to its file unless marked `pub`.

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

**Pure data** is stored entirely by value, with no owned heap memory, resources or cleanup duty. It needs no `free`. Only pure data may have `Copy`, and it must opt in with `has Copy`.

## Ownership, borrowing and mutability

**Nothing is passed as a bare named value.** Code passes a borrow, moves ownership or passes a fresh value, such as a literal or a function result. An existing borrow, or a plain `T` being forwarded in generic code, can be passed along as it is. Operators such as `a.level * a.strength` read values in place.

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

The same rule covers numbers: pass `@id` to give it away or `id.copy()` to keep it. Numbers have `Copy` built in. Parameters, returns and fields that hold owned values use `@`.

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
- An owner can gain write access unless the value is frozen for threads. A borrower cannot upgrade a read-only borrow.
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
func set_title(player: &mut Player, title: @String) {
    let old = player.title.replace(Maybe::Some(@title));
    @old.free();
}
```

**Safeguard:** a call taking `&mut` cannot keep borrows into that value's owned contents alive across it. The rule is conservative and needs no extra annotation. Inside a function, invalidating changes must apply the same protection to borrows that may refer to the same value.

```c
let old_title = &player.title?;
player.set_title(@title);
old_title.print();      // error: the old text may be freed
```

**Failed consuming operations panic for now.** This applies when an operation has taken ownership and then fails. A panic stops the program without running `defer` actions. Fallible operations that only borrow, such as `clone`, still return `Fate`.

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

Functions are written as `func name(param: Type) Return`.

```c
func inspect(user: &User)
func update(user: &mut User)
func store(user: @User)
func new(name: @String) @User
```

**Methods** need no block. A function whose first parameter is a type from its own file can use dot syntax.

- `user.update()` adds the receiver's borrow automatically. It still requires write access.
- `user::update(&mut user)` is the explicit form, using the `user` file namespace.
- A consuming method must be visible at the call, as in `@file.close()`.
- In a consuming call, `@` applies to what the method is called on, as in `@player.title.free()`.

### Abilities

An `ability` is a set of required functions. A type opts in explicitly with `has`; a matching function name is not enough.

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

`has Ability;` asks for the generated implementation, and is an error if one cannot be generated. `has Ability { }` supplies your own.

- `.copy()` requires `has Copy`. It is only for pure data and cannot fail.
- `.clone()` requires `has Clone`. It may allocate, so it returns a `Fate`.
- `Clone` may be generated when every owned field supports cloning or copying.
- Borrowed fields copy the borrow and keep its lifetime limit.
- Files, locks and similar resources need their own definition of cloning, or none.

### Generics

Generics use `<T>`, and bounds use `has`. **A plain `T` takes the argument's actual mode, but the body can rely only on what the signature guarantees.** It is a tool for generic forwarding, as `Maybe` and `Fate` need. Signatures should state any further permission they require.

| Parameter | Accepts | Body can |
| --- | --- | --- |
| `a: T` | Any mode, including `&`, `&mut`, `@`, `@mut`, `&#` and `@#` | Read it and pass it on |
| `a: mut T` | `&mut` or `@mut` | Also write to it |
| `a: @T` | Ownership | Move, free or leak it |
| `a: &T` | A borrow | Read it and pass the borrow around freely |

- What happens to the caller depends on what is passed. Passing `@name` consumes `name`, even when the parameter is a plain `T`.
- A plain `T` or `mut T` might be owned. The body must pass it on exactly once on every path: return it, or put it in something returned or passed further. It cannot drop or duplicate it.
- To use a value freely without taking ownership, require `&T`.
- A returned borrow keeps its original lifetime. A returned owner keeps its cleanup duty.
- A type argument records its mode: `Maybe<@String>` owns, `Maybe<&String>` borrows and `Maybe<&#Config>` holds a frozen borrow.

```c
func some<T>(a: T) Maybe<T> {
    return Maybe::Some(a);
}

// alternative calls
let x = some(&name);         // Maybe<&String>, you keep name
let y = some(@name);         // Maybe<@String>, name is consumed

struct Pair<T> {
    first: mut T,
    second: mut T,
}

func unwrap<T>(value: @Maybe<@T>) @T

func duplicate<T has Clone>(value: &T) @Fate<@T, @AllocError> {
    return value.clone();
}

func consume<T>(value: @T) {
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

## Enums, Maybe, Fate and defer

Enum variants can hold data and are always qualified, both when creating and matching them. `Maybe<T>` is `Maybe::Some` or `Maybe::None`. `Fate<T, E>` is `Fate::Ok` or `Fate::Err`.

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

Matching `&value` borrows its contents; matching `@value` consumes it. `if ... is` handles an optional branch, and `match` handles several cases.

### The `?` operator

**`?` alone passes failure up. `? { }` handles it in your own block.** Both work on `Maybe` and `Fate`. Neither asserts or crashes.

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

- `?` alone on a `Maybe` requires a function returning `Maybe`. On a `Fate`, it requires a `Fate` with a compatible error and ownership of that error.
- A handler block must either `out` a value matching what success would give, or leave the current path, for example with `return`, `break` or `continue`.
- `? { }` also works after `is` with any enum. Custom enums require the block.
- There is no ternary operator, which would conflict with `?`.
- In an `if`, `while` or `match` header, a `{` after `?` starts the statement's body. Parenthesize a handler used there.
- There is no postfix `!`. Prefix `!ready` and `!=` keep their C meanings.
- Conversion between `Maybe` and `Fate` is explicit.

### Binding what remains

`? (rest)` before a handler block binds what is left after excluding the checked variant. With `Fate`, this gives the error.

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

`Maybe` has `.is_some()`, `.is_none()` and `.map`; `Fate` has `.is_ok()`, `.is_err()` and `.map`. The first version of `.map` takes closures that capture nothing.

### Cleanup on exit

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

- `output` is already a borrow. It cannot be kept after the deferred block. `_` ignores a value in a pattern.
- `defer (&output)` is allowed only in a function's outermost scope, in a function that returns a value.
- Deferred actions run in reverse order, only if execution reached them. A move inside one happens when it runs.
- The compiler checks ownership at every exit and rejects code it cannot prove correct. Each owner must be freed, moved or leaked exactly as required on that path.
- Return values are evaluated before deferred actions. A result cannot borrow something those actions free.
- Neither `return` nor `?` can leave a deferred block.

## Threads and channels

**A thread cannot use data that another thread may change.** A read-only borrow alone is not enough, since someone else may hold `&mut`.

- A thread owns the data it changes.
- Data shared between threads must be frozen.
- The owner of borrowed data must outlive the threads using it.
- Channels, modeled on Go's, move owned values between threads. What they send cannot carry unsafely shared contents.

Threads start with `std::thread::spawn()`, which returns a handle that can be watched. The standard library details will be designed later.

### Frozen data

`@#T` is a frozen owner and `&#T` is a frozen borrow.

```c
let config = #@config_data;   // @#Config
start_worker(&#config);       // &#Config
start_worker(&#config);

// after both workers finish
@config.free();
```

- Freezing consumes the owner and requires that no borrows of any kind are live.
- It covers everything inside the value. Contents that still allow mutation, such as `&mut` fields, are rejected.
- Frozen borrows can be passed freely, including between threads, within the owner's lifetime. The owner cannot free the value while any remain.
- There is no thawing: a frozen value stays read-only until freed.

## C interop

`import c;` gives access to C under the `c` namespace, with sub-namespaces as in `c::std::fs::abc`. Underscores in C names map to sub-namespaces through explicit binding rules, not blind splitting, so names such as `size_t` stay sensible.

Direct C calls require `raw`. The language is a subset of C with additions and is not source-compatible with C. The built-in standard library wraps them in plain interfaces that follow the language's rules.

### Raw blocks

`raw` is still this language. It permits unchecked operations: using raw pointers, calling C directly and holding `c` blocks. Ownership, borrowing and `defer` are otherwise checked as usual.

A `raw` block wraps raw data into safe values, and can be an expression that yields with `out`. The code in it is responsible for making the result safe. The exact conversion rules are still to be defined.

```c
raw {
    c::stdio::puts(text_ptr);
}
```

### C blocks

A `c` block holds real C with listed inputs and at most one typed result. It must sit inside a `raw` block: the `c` block gives raw data, which `raw` wraps into safe code. It is an expression. The language compiler does not translate or check its body, but the C compiler still compiles it.

```c
let a = raw {
    let result = c(@len) @u32 {
        return MY_C_MACRO(len);
    };
    out @result;
};

raw {
    c(&mut counter) {       // no type means no result
        counter->value++;
    }
}
```

Each block compiles to a small C function:

```c
static inline uint32_t gruv_c_block_1(size_t len) {
    return MY_C_MACRO(len);
}

uint32_t a = gruv_c_block_1(len);
```

- `return` only leaves the block and provides its result, so it cannot skip the caller's `defer` actions. An ordinary `goto` also stays inside. Preventing `longjmp` from escaping is the programmer's responsibility.
- The block cannot directly access other local variables. Inputs keep their names, and C globals and macros remain visible.
- The C compiler can usually inline the function, but this is not guaranteed.
- **The signature is trusted.** `&` promises that C only borrows, `@` that it takes ownership, and an `@T` result that the caller receives ownership. The C code must uphold this, including not keeping a borrowed pointer after returning.
- The body uses C syntax and types. A `&mut Counter` input arrives as `Counter *`. Types without a defined C mapping are rejected.
- A missing result must be a C compiler error.
- `#include` stays outside the blocks and is handled at file level through `import c`. A `#define` inside a block can still affect later C code.
- The lexer must find the closing brace correctly despite braces in C strings and comments, and account for macros with unmatched braces.

## Compiling to C23

**The language compiler enforces ownership and lifetimes.** They exist only as compile-time rules, and the output is ordinary C23.

| Language type | C type |
| --- | --- |
| `&User` | `const User *` |
| `&mut User` | `User *` |
| `@User` | `User` |
| `@*User` and `*User` | `User *` |
| `@#User` and `&#User` | `User` and `const User *` |

- `let` provides type inference in the language. The compiler emits explicit C types, not `auto`.
- It emits `const` mainly in function signatures and simple pointers. C's `const` is not the source of enforcement.
- An owner gaining write access may need a cast. Writable storage must therefore never be emitted as a `const` object. String literals and `const` globals cannot become owners.
- Aliasing pointers are never marked `restrict`.
- The compiler inserts `defer` actions at the relevant exits.
- Generics are monomorphized: each concrete type used gets its own C version. This avoids runtime dispatch but can increase code size.
- C declarations must state whether they borrow, take or return ownership, and which deallocator applies.

## Example program

This program shows moves, borrows, copying, cloning, a replacement through `&mut` and explicit cleanup. `String`, `io` and struct literal syntax are placeholders.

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

pub func level_up(player: &mut Player) {
    player.stats.level += 1;
}

pub func set_title(player: &mut Player, title: @String) {
    let old = player.title.replace(Maybe::Some(@title));
    @old.free();
}

pub func title_length(player: &Player) @Maybe<@usize> {
    let title = &player.title?;
    return Maybe::Some(title.len());
}

pub func print(player: &Player) {
    io::println("{}: power {}", &player.name, player.power());
}

pub func retire(player: @Player) {
    defer @player.free();
    player.print();
}
```

`main.gruv`

```c
import player;
import alloc;

func main() @Fate<@i32, @AllocError> {
    let name = String::from("Ada")?;
    let hero = mut player::new(1, @name);
    defer (&output) {
        if output is Fate::Err(_) {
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

    return Fate::Ok(0);
}
```

## Open questions

- [ ] **C interop (later):** how do C block types map to C, how does `raw` convert results to safe values, and what are the rules for underscores, ownership and nullable pointers?
- [ ] **Heap pointers:** what is the final name of the allocator function, how does it report failure, and how is allocator origin retained?
- [ ] **Generics:** how does `&mut` work as a type argument?
- [ ] **Closures:** how do captures and parameter modes follow the ownership rules?
- [ ] **Shared pointers (later):** handles, cloning, mutability, cycles, weak handles and atomic counts.
- [ ] **Threads (later):** the handle, joining and channel types in the standard library.
- [ ] **Naming checks:** see "Still to check" in `toolchain-spec.md` (GitHub extension list, `gruv` command, registries, domains, trademarks).
