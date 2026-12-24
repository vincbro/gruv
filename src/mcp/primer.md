# Gruv in five minutes

Gruv compiles to C23. This is for someone who knows Rust and C and has never seen Gruv. It describes what the compiler does today, which is less than the specs promise, and each topic below goes deeper.

## The tools

- `gruv check FILE` prints every error with a code (`E0344`) and the places that led to it. `gruv explain E0344` says what a code means, with a wrong and a right program. In this server: the `check` and `explain` tools.
- `gruv run FILE` compiles and runs, `gruv build FILE` writes the C to `build/NAME/`.
- `gruv signature FILE [NAME]` says how each proc takes its parameters (`@`, `@mut`, `&`, `&mut`), what it returns, whether it is `pub` or `raw`, and what the structs hold, as JSON. `gruv c FILE [--lines A-B | --item NAME]` prints the C that part became, with the Gruv lines it came from. In this server: the `signature` and `c` tools. Use `signature` before calling a proc you did not write, and `c` to see what `raw` or a borrow turned into.
- `gruv inspect FILE LINE[:COL]` says what the compiler knows at a line: each variable in scope with its type, how it is held (`own`, `own_mut`, `borrow`, `borrow_mut`), whether it can be reassigned or written to, where it is declared, whether it is moved before and after that statement (on every path, on some path, or not) and where, and its last use. `gruv inspect FILE --name X` does the same for a variable, and for a proc (signature, what it calls, what calls it) or a struct (fields, abilities). In this server: the `inspect` tool. Use it when `check` says a value was moved and you want to see which paths moved it.
- Write the program, check it, read the codes, fix, repeat. Don't guess a fix for an error you don't understand: call `explain`.

## What a program looks like

A program starts at `proc main`, which takes nothing and returns `i32` (the exit code) or nothing. `proc` is the only kind of function. There are no strings you can print and no heap yet: printing goes through `raw` (below).

```gruv
// exit: 7
struct Point {
    x: @i32,
    y: @i32,
}

proc sum(p: &Point) i32 {
    return p.x + p.y;
}

proc main() i32 {
    let p = Point { x: 3, y: 4 };
    return sum(&p);
}
```

- Numbers: `i8 i16 i32 i64 isize u8 u16 u32 u64 usize f32 f64 bool`. Nothing converts to anything else. A literal takes its type from where it is used, else `i32` or `f64`. `+ - *` panic on overflow (exit code 101), `+%` wraps.
- `let x = 1;` is read-only. `let mut x = 1;` allows `x = 2;`. `let p = mut Point { .. }` makes the struct writable, and a field must also be declared `@mut` before `p.x = 5;` works. The two `mut`s are different on purpose.
- `if cond { } else if cond { } else { }` has no parentheses around the condition and always has braces. `while cond : (i += 1) { }` runs the step after every pass. There is no `for` yet. The condition must be a `bool`.
- A struct literal needs `(parentheses)` around it in an `if` or `while` header.
- Procs can be used before they are defined. A proc that returns a value must return on every path.

## Ownership: the part that is not Rust

A value that is not a plain number is never used bare. Every use says what happens to it:

| Write | Meaning |
| --- | --- |
| `@p` | move: `p` is gone afterwards |
| `&p` | read-only borrow, for a parameter `q: &Point` |
| `&mut p` | writable borrow, for a parameter `q: &mut Point`; `p` must be writable |
| `p.copy()` | a copy, only if the struct says `Point has Copy;` and all its fields are plain data |

The same goes for numbers, which are values like any other: `let b = a;` is an error (`E0341`), write `let b = a.copy();` or `let b = @a;`. Arithmetic and comparisons read in place and need no mark: `a + 1`, `n * factorial(n.copy() - 1)`. A fresh value such as `n - 1` or `5` needs none either.

- A parameter `p: @Point` owns the value (for numbers a bare `u32` means `@u32`), `&Point` and `&mut Point` borrow it. The caller repeats the mark at the call: `eat(@p)`, `look(&p)`, `poke(&mut p)`. A missing or wrong mark is an error (`E0352`, `E0353`).
- A borrow lasts for one call. `let view = &p;`, a field of type `&T` and a proc that returns `&T` are errors for now.
- Moves are tracked through branches and loops: moved in one branch means moved afterwards, and moving a variable inside a loop is an error unless the loop ends there.
- Assigning a new value to a `let mut` variable brings a moved one back.
- Methods: a proc whose first parameter is a struct of its own file is called with a dot. `c.bump()` borrows `c`, and one that takes ownership must be written `@c.finish()`.
- Fields are `name: @i32,` (owned) and are private to their file unless the struct is `pub open struct`. Moving a field out of a struct is not supported: use `.copy()`.

## Raw: how to print and talk to C

`raw { .. }` pastes C into the generated file, and `raw proc` is a proc with a C body. Callers use it like any proc, and the C text is not checked by gruv. Types from C are `c::int32_t`, `c::char` and so on, a string literal is a `&c::char`, and `*c::void` is a raw pointer.

```gruv
// prints: 42
raw {
    #include <stdio.h>
}

raw proc print_int(n: i32) {
    printf("%d\n", n);
}

proc main() {
    print_int(42);
}
```

## Mistakes to expect

- **Writing Rust.** There are no `fn`, `->`, `&self`, `impl`, `match`, `Vec`, `String`, `println!`, generics, enums, traits, closures, arrays or `for`. Procs, structs, `has Copy` and `raw` are all there is. Don't reach for the standard library: there is none yet.
- **A bare variable where a mark is needed.** `let b = a;`, `f(p)` and `return p;` need `@p`, `&p` or `p.copy()` (`E0341`, `E0352`, `E0353`). `return n;` with a number needs `return n.copy();`.
- **Using something after `@`.** `@p` gives it away: any later use of `p` is `E0344`. Copy it instead, or reassign a `let mut`.
- **`Point has Copy;` is separate from the struct**, after its closing brace, with a semicolon.
- **`mut` in the wrong place.** `let mut p` does not let you write `p.x`. You need `let p = mut Point { .. }` and `x: @mut i32`.
- **Mixing number types.** `u8 + i32` is an error. Annotate: `let b: u8 = 2;`.
- **Struct fields need `@`**: `x: @i32`. A struct needs at least one field and an uppercase name.
- **Imports.** `import player;` finds `player.gruv` next to the main file, and what you call from it has to be `pub`.
- **Returning a borrow or storing one in a struct.** Not possible yet (`E0326`, `E0327`). Return an owned value or a number.

Every error has a code. When a program is rejected, run `check`, then `explain` on the code, then read the topic that is named after the feature.
