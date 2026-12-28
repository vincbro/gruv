# Gruv in five minutes

Gruv compiles to C23. This is for someone who knows Rust and C and has never seen Gruv. It describes what the compiler does today, which is less than the specs promise, and each topic below goes deeper.

## The tools

- `gruv check FILE` prints every error with a code (`E0344`) and the places that led to it, or `ok: no errors in FILE` when there are none (the `check` tool returns `ok: true`). `gruv explain E0344` says what a code means, with a wrong and a right program. In this server: the `check` and `explain` tools.
- `gruv run FILE` compiles and runs, `gruv build FILE` writes the C to `build/NAME/`.
- `gruv signature FILE [NAME]` says how each proc takes its parameters (`@`, `@mut`, `&`, `&mut`), what it returns, whether it is `pub` or `raw`, and what the structs and enums hold, as JSON. `gruv c FILE [--lines A-B | --item NAME]` prints the C that part became, with the Gruv lines it came from. In this server: the `signature` and `c` tools. Use `signature` before calling a proc you did not write, and `c` to see what `raw` or a borrow turned into.
- `gruv inspect FILE LINE[:COL]` says what the compiler knows at a line: each variable in scope with its type, how it is held (`own`, `own_mut`, `borrow`, `borrow_mut`), whether it can be reassigned or written to, where it is declared, whether it is moved before and after that statement (on every path, on some path, or not) and where, and its last use. `gruv inspect FILE --name X` does the same for a variable, and for a proc (signature, what it calls, what calls it) or a struct (fields, abilities). In this server: the `inspect` tool. Use it when `check` says a value was moved and you want to see which paths moved it.
- `gruv diff OLD NEW` says what a change did to the guarantees (see below). In this server: the `diff` tool. Run it before you call a fix done: an error that went away because a `raw` crept in is not fixed.
- `gruv run` and `gruv build` print each error once, in the same form as `check`.
- Write the program, check it, read the codes, fix, repeat. Don't guess a fix for an error you don't understand: call `explain`.

## What a program looks like

A program starts at `proc main`, which takes nothing and returns `i32` (the exit code) or nothing. A function is a `proc` (may do anything) or a `func` (pure: it calls only funcs and `raw` functions and takes no `&mut`, `E0367`, `E0368`); `main` is a `proc`. There are no strings you can print and no heap yet: printing goes through `raw` (below).

```gruv
// exit: 7
struct Point {
    x: @i32,
    y: @i32,
}

proc sum(p: &Point) @i32 {
    return p.x + p.y;
}

proc main() @i32 {
    let p = Point { x: 3, y: 4 };
    return sum(&p);
}
```

- Numbers: `i8 i16 i32 i64 isize u8 u16 u32 u64 usize f32 f64 bool`. Nothing converts to anything else. A literal takes its type from where it is used, else `i32` or `f64`. `+ - *` panic on overflow (exit code 101), `+%` wraps.
- `let x = 1;` is read-only. `let mut x = 1;` allows `x = 2;`. `let p = mut Point { .. }` makes the struct writable, and a field must also be declared `@mut` before `p.x = 5;` works. The two `mut`s are different on purpose.
- `if cond { } else if cond { } else { }` has no parentheses around the condition and always has braces. `while cond : (i += 1) { }` runs the step after every pass. There is no `for` yet. The condition must be a `bool`.
- A struct literal needs `(parentheses)` around it in an `if` or `while` header.
- Procs can be used before they are defined. A proc that returns a value must return on every path.

## Files and modules: `::`, never `.`

`import shapes;` finds `shapes.gruv` next to the main file. Everything from it is reached as `shapes::item` or `shapes::Type`, and only what it marks `pub`. A dot is for fields and methods, so `shapes.area(..)` is an error (`E0307`).

```gruv
// file shapes.gruv
pub struct Rect {
    w: @i32,
    h: @i32,
}

pub proc make(w: @i32, h: @i32) @Rect {
    return Rect { w: w.copy(), h: h.copy() };
}

pub proc area(r: &Rect) @i32 {
    return r.w * r.h;
}
```

```gruv
// exit: 12
import shapes;

proc main() @i32 {
    let r = shapes::make(3, 4);
    return shapes::area(&r);
}
```

## What a change did: `diff`

`gruv diff OLD.gruv NEW.gruv` (the `diff` tool takes `old` and `new` as `{source, imports}`, or `old_path` and `new_path`) compares two programs that both pass `check` and lists what changed in what they promise, one line each (the line is in the new file): `kind`, the item as `module::name`, the line and a detail. The kinds are `raw_added`, `raw_removed`, `copy_added`, `copy_removed` (the number of `.copy()` calls in a body, and `has Copy`), `func_became_proc`, `proc_became_func`, `freeze_added`, `freeze_removed`, `leak_added`, `leak_removed`, `try_added`, `try_removed`, `param_changed` (a parameter that now moves or borrows differently), `signature_changed`, `item_added`, `item_removed` and `visibility_changed`. Code that only changed in layout or comments gives no changes, and a program that does not check gives its errors and no diff. A body that gains or loses a `.leak()` is `leak_added` or `leak_removed`.

```gruv
// before
func twice(n: @i32) @i32 {
    return n + n;
}

proc main() @i32 {
    return twice(2);
}
```

```gruv
// after
proc twice(n: @i32) @i32 {
    return n.copy() + n.copy();
}

proc main() @i32 {
    return twice(2);
}
```

```text
main.gruv:2: copy_added main::twice: `.copy()` calls: 0 -> 2
main.gruv:2: func_became_proc main::twice: func -> proc
```

## Ownership: the part that is not Rust

Three patterns come up all the time, so learn them first:

- A bare number variable is not allowed where a value is wanted: write `return n.copy();`, `let c = n.copy();` or `f(n.copy())` (or `@n` to move it). Otherwise `E0341`.
- Operators read in place, so `x = x + 1;`, `a * b` and `n < 10` need no mark.
- Any other value is marked at every use: `@p`, `&p`, `&mut p`, `p.copy()`.

Every written type says how its value is held: `@` owned, `&` borrowed, `#` frozen. A return type, a parameter, a field, a `let` annotation and a type argument are all written with it, numbers too (`n: @i32`, `let mut at: @usize = 0;`, `Maybe<@i32>`), and a bare one is `E0417`. A type parameter (`T`) and a pointer (`*c::void`) are the exceptions.

A value that is not a plain number is never used bare. Every use says what happens to it:

| Write | Meaning |
| --- | --- |
| `@p` | move: `p` is gone afterwards |
| `&p` | read-only borrow, for a parameter `q: &Point` |
| `&mut p` | writable borrow, for a parameter `q: &mut Point`; `p` must be writable |
| `p.copy()` | a copy, only if the struct says `Point has Copy;` and all its fields are plain data |

The same goes for numbers, which are values like any other: `let b = a;` is an error (`E0341`), write `let b = a.copy();` or `let b = @a;`. Arithmetic and comparisons read in place and need no mark: `a + 1`, `n * factorial(n.copy() - 1)`. A fresh value such as `n - 1` or `5` needs none either.

- A parameter `p: @Point` owns the value (a number too: `n: @u32`), `&Point` and `&mut Point` borrow it. The caller repeats the mark at the call: `eat(@p)`, `look(&p)`, `poke(&mut p)`. A missing or wrong mark is an error (`E0352`, `E0353`).
- A borrow lasts for one call. `let view = &p;`, a field of type `&T` and a proc that returns `&T` are errors for now.
- Moves are tracked through branches and loops: moved in one branch means moved afterwards, and moving a variable inside a loop is an error unless the loop ends there.
- Assigning a new value to a `let mut` variable brings a moved one back.
- Methods: a proc whose first parameter is a struct of its own file is called with a dot. `c.bump()` borrows `c`, and one that takes ownership must be written `@c.finish()`.
- Fields are `name: @i32,` (owned) and are private to their file unless the struct is `pub open struct`. Moving a field out of a struct is not supported (`E0348`): use `.copy()`.
- A pointer (`*c::void`, `@*c::void`) owns memory, and so does a struct or enum that holds one. It has to be freed, moved or leaked on every path: `@p.free();` frees it, `@p.leak();` gives up the duty on purpose, and a pointer still owned at the end of its scope or at a `return` is `E0400`. After `@p.free()` any use of `p` is `E0401`. `p.copy()` of a pointer is `E0404`, and giving an owner a new value or dropping a call's owning result is `E0402` or `E0403`.
- `defer @p.free();` (or `defer { .. }`) runs at every exit of its block, last written first, so an early `return` frees too. A `defer` cannot `return`, `break` or `continue` out (`E0407`) or hold another `defer` (`E0408`).

## Enums, `match` and `if ... is`

A variant is always written with its enum, to make it and to look at it. A variant holds any number of values, and a `match` names every variant once (no catch-all, `E0381`):

```gruv
// exit: 6
enum Shape {
    Circle(@i32),
    Rect(@i32, @i32),
    Empty,
}

func area(shape: &Shape) @i32 {
    match shape {
        Shape::Circle(r) => { return 3 * r.copy() * r.copy(); }
        Shape::Rect(w, h) => { return w.copy() * h.copy(); }
        Shape::Empty => { return 0; }
    }
}

proc main() @i32 {
    let a = Shape::Rect(2, 3);
    if &a is Shape::Circle(r) {
        return 1;
    }
    return area(&a);
}
```

- `match &a` (or a borrow that was passed in, as `shape` above) makes the names in the arms borrows: read a number with `r.copy()`. `match @a` consumes `a`, and the names own what they take. `_` takes a value and does not name it.
- An arm is a block, or one statement and a comma (`Shape::Empty => return 0,`). `match` is a statement, not a value.
- While a borrowing `match` or `if ... is` runs, the variable cannot be moved or written (`E0384`). `&mut` and the result of a call cannot be matched yet (`E0383`).
- `has Copy` on an enum needs every value in it to be pure data that has `Copy`. `==` on an enum is an error.

## Generics, `Maybe` and `Result`

A struct, an enum or a proc takes type parameters in `<..>`. The arguments are worked out from what is built, from the type that is expected and from the arguments of a call. When nothing fixes them, write them: `Maybe<i32>::None`, `nothing<bool>()` (`E0387`). `Maybe<T>` and `Result<T, E>` are in the language and need no import, and are matched like any enum:

```gruv
// exit: 5
struct Pair<A, B> {
    first: A,
    second: B,
}

proc keep<T>(a: T) T {
    return a;
}

proc find(key: @i32) @Maybe<@i32> {
    if key == 1 {
        return Maybe::Some(4);
    }
    return Maybe::None;
}

proc main() @i32 {
    let p = Pair { first: 1, second: true };
    let found = find(1);
    match &found {
        Maybe::Some(n) => { return keep(n.copy() + p.first.copy()); }
        Maybe::None => { return 0; }
    }
}
```

- A type argument is `T` or `@T`: not `&T` or `#T` (`E0386`). There are no bounds (`<T has Clone>` is `E0390`), so a generic body cannot read a field of a `T`, add two or copy one. A bare `a: T` is passed on by its name and moves.
- `Pair<A, B> has Copy;` gives `Copy` to the instances that are pure data. `Pair<i32, *c::void>` is not (`E0370`).
- The methods of `Maybe` and `Result` (`.is_some()`, `.map`) are not built: use `match` and `if ... is`.

### `?` passes a failure up, `? { .. }` handles it

`value?` is the data of the `Some` or the `Ok`, and a `None` or an `Err` ends the proc right there with the same `None` or `Err`, so the proc returns the same kind (`Maybe` or `Result`) with the same error type: nothing is converted (`E0411`). It works on a call or on a moved variable (`@r?`), and nowhere else (`E0410`, an enum of your own too). It is an exit like `return`: whatever the proc still owns has to be freed, moved or leaked on that path or deferred (`E0400`, naming the `?`), and the `defer`s run. A `?` cannot follow an operand in the same expression that holds an owner built earlier (`take(make(), count()?)` is `E0412`): bind it with `let` first. A `?` cannot be in a deferred block (`E0407`).

```gruv
proc half(n: @i32) @Result<@i32, @i32> {
    if n % 2 == 1 {
        return Result::Err(n.copy());
    }
    return Result::Ok(n / 2);
}

proc quarter(n: @i32) @Result<@i32, @i32> {
    let h = half(n.copy())?;
    let q = half(h.copy())?;
    return Result::Ok(q.copy());
}

proc main() @i32 {
    let n = half(7)? (odd) {
        out odd.copy() + 100;
    };
    let r = quarter(8);
    match @r {
        Result::Ok(v) => { return v.copy() + n - 109; }
        Result::Err(e) => { return 1; }
    }
}
```

`value? { .. }` runs the block when `value` fails, and the block ends in `out value;`, which is the value of the whole `?`, or leaves with `return`, `break` or `continue` (`E0413`). `value? (name) { .. }` also binds the failure, which the block owns (a `Maybe` has nothing to bind, `E0416`; throwing away an error that owns memory is `E0403`). `out` is only written in such a block (`E0414`), and a handler block is not written in the header of a `while` (`E0415`). In the header of an `if` the `{` after a `?` is the body: write the handler in parentheses.

## Raw: how to print and talk to C

`raw { .. }` pastes C into the generated file, and `raw name(..) { .. }` is a function with a C body, with no `func` or `proc` in front. Callers use it like any function, and the C text is not checked by gruv. Types from C are `c::int32_t`, `c::char` and so on, a string literal is a `&c::char`, and `*c::void` is a raw pointer that owns what it points to: a raw function that allocates returns `@*c::void`, one that only reads takes `&*c::void` (a `void * const *` in C, so write `*p`), and one that frees takes `@*c::void`.

```gruv
// prints: 42
raw {
    #include <stdio.h>
}

raw print_int(n: @i32) {
    printf("%d\n", n);
}

proc main() {
    print_int(42);
}
```

## Mistakes to expect

Each of these comes from writing Rust, with the code you get and the fix:

| You wrote | You get | Write |
| --- | --- | --- |
| `shapes.area(&r)` | `E0307` unknown variable `shapes` | `shapes::area(&r)`, after `import shapes;` |
| `return n;` or `let b = a;` with a number | `E0341` | `return n.copy();`, `let b = a.copy();` |
| `let c = Counter { .. }; c.n = 1;`, also with `let mut c` | `E0349` read-only | `let c = mut Counter { .. };` and `n: @mut i32` |
| `poke(&mut q)` where `let q = ..` | `E0349` `q` is read-only | declare it `let q = mut ..;` |
| `a = 2;` where `let a = 1;` | `E0311` | `let mut a = 1;` |
| `eat(@p); eat(@p);` | `E0344` moved | borrow with `&p`, or copy with `p.copy()` |
| `let r = &mut q;` or `let v = &p;` | `E0343` | pass the borrow straight to a call: `poke(&mut q)` |
| `let p = alloc(4);` and no `@p.free();` | `E0400` | `@p.free();` or `@p.leak();`, or `defer @p.free();` right after the `let` |

- **Writing Rust.** There are no `fn`, `->`, `&self`, `impl`, `Vec`, `String`, `println!`, traits, closures, arrays or `for`. Procs, structs, enums with `match`, generics (`Pair<A, B>`, `proc keep<T>(a: T) T`, no bounds), `Maybe` and `Result` (matched, with no methods), `has Copy` and `raw` are all there is. Don't reach for the standard library: there is none yet.
- **A bare variable where a mark is needed.** `let b = a;`, `f(p)` and `return p;` need `@p`, `&p` or `p.copy()` (`E0341`, `E0352`, `E0353`). `return n;` with a number needs `return n.copy();`.
- **Using something after `@`.** `@p` gives it away: any later use of `p` is `E0344`. Copy it instead, or reassign a `let mut`.
- **`Point has Copy;` is separate from the struct**, after its closing brace, with a semicolon.
- **`mut` in the wrong place.** `let mut p` does not let you write `p.x`. You need `let p = mut Point { .. }` and `x: @mut i32`.
- **Mixing number types.** `u8 + i32` is an error. Annotate: `let b: u8 = 2;`.
- **Struct fields need `@`**: `x: @i32`. A struct needs at least one field and an uppercase name.
- **Imports.** `import player;` finds `player.gruv` next to the main file, and what you call from it has to be `pub`.
- **Returning a borrow or storing one in a struct.** Not possible yet (`E0326`, `E0327`). Return an owned value or a number.

Every error has a code. When a program is rejected, run `check`, then `explain` on the code, then read the topic that is named after the feature.
