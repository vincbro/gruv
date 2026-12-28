# The Gruv book

*Work in progress. It grows with the compiler, and it describes only what `gruv` accepts today.*

This book is for reading, and for telling me what is wrong with the design. Each chapter covers something the V0 compiler can do, with examples that really run: every code block fenced as `gruv` is compiled and run by `cargo test`, and its first line says what must happen (`// exit: 3`, `// panic: ...` or `// error: ...`). If the book and the compiler disagree, the test fails.

Where I had to choose something the spec doesn't say, or where the design felt wrong while building it, there is a flag:

> **⚑ Flag 0: an example.** What I did, and the question for you.

All the flags are collected in [the last chapter](#flags-the-questions-in-one-place). Flags that are also tracked as holes live in [`HOLES.md`](HOLES.md), and the questions are in the spec's open questions.

**Contents**

1. [A first program](#1-a-first-program)
2. [Numbers and `let`](#2-numbers-and-let)
3. [When arithmetic goes wrong](#3-when-arithmetic-goes-wrong)
4. [Making decisions and repeating](#4-making-decisions-and-repeating)
5. [Procs](#5-procs)
6. [Structs](#6-structs)
7. [Writing to a struct](#7-writing-to-a-struct)
8. [Lending with `&`](#8-lending-with-)
9. [Giving away with `@`, and copying](#9-giving-away-with--and-copying)
10. [Methods](#10-methods)
11. [Structs inside structs](#11-structs-inside-structs)
12. [Enums and `match`](#12-enums-and-match)
13. [More than one file](#13-more-than-one-file)
14. [Raw: dropping down to C](#14-raw-dropping-down-to-c)
15. [What the compiler says no to](#15-what-the-compiler-says-no-to)
16. [Not yet](#16-not-yet)
16. [Flags: the questions in one place](#flags-the-questions-in-one-place)

---

## 1. A first program

```gruv
// exit: 3
proc main() @i32 {
    return 1 + 2;
}
```

A program starts at `proc main`. It takes no parameters and returns an `i32`, which becomes the exit code, or returns nothing. Run it with `cargo run -- run file.gruv`, or build it with `cargo run -- build file.gruv` and read the C it made in `build/file/`.

Everything the compiler writes is plain C23, one `.c` and one `.h` per `.gruv` file, plus a small runtime in `gruv.h`.

> **⚑ Flag 1 (decided): `raw` first, then the library.** Strings and printing wait. The way to print today is a `c` block in a `raw` block (chapter 15), which is also how the standard library will be built. When `String`, `List`, the heap and `io` arrive they take their API from Rust's `std` where the ownership model allows it, so a Rust programmer finds what they expect. The open part is only the order: which of those comes first once `raw` works.

## 2. Numbers and `let`

There are ten integer types (`i8` `i16` `i32` `i64` `isize`, `u8` `u16` `u32` `u64` `usize`), two floats (`f32` `f64`) and `bool`. **Nothing converts to anything else**, not even `u8` to `u32`.

```gruv
// exit: 12
proc main() @i32 {
    let x = 10;                  // i32, because nothing says otherwise
    let big: @u64 = 5000000000;   // the annotation decides what the literal is
    let mut count: @u8 = 0;
    count = count + 2;
    if big > 1 {
        return x + 2;
    }
    return 0;
}
```

- A literal takes its type from where it is used. With nothing around it, an integer is `i32` and a float is `f64`.
- A literal that doesn't fit its type is an error, at compile time.
- Everything is immutable. `let mut` allows assigning a new value.
- An inner block may declare a name again (`let x = x + 1;`), but one block may not declare the same name twice.

```gruv
// error: expected `u8`, found `i32`
proc main() {
    let a: @u8 = 1;
    let b = 2;
    let c = a + b;
}
```

Here `b` became an `i32`, and `a + b` mixes types. The compiler does not guess, and the fix is to write `let b: @u8 = 2;`.

> **⚑ Flag 2: what the type of `let n = 0` should be.** The spec lists "the type of a literal" as undecided. The compiler does the Zig-ish thing: a literal takes its type from where it is used, and falls back to `i32` and `f64`. The fallback is the part that bothers me: `let n = 0;` followed by `xs[n]` would want `usize`. Should a literal with no context be an error instead, so every `let` of a number says its type or gets it from the value?

## 3. When arithmetic goes wrong

`+` panics when the result doesn't fit. A panic prints a message with the place in the source and exits with code 101.

```gruv
// panic: integer overflow
proc main() {
    let x: @u8 = 255;
    let y = x + 1;
}
```

`+%` wraps instead, as in Zig. The same panic is used for `-`, `*`, a negation that doesn't fit, division and remainder by zero, and `MIN / -1`.

```gruv
// exit: 0
proc main() @i32 {
    let x: @u8 = 255;
    let y = x +% 1;     // 256 doesn't fit, so it wraps around to 0
    if y == 0 {
        return 0;
    }
    return 1;
}
```

> **⚑ Flag 3: only `+` has a wrapping form.** The spec decides `+` panics and `+%` wraps, and says nothing about the rest. I made `-`, `*`, unary `-`, `/` and `%` panic too, because silently wrapping is exactly what this language is against. But there is no `-%` or `*%` yet, so a hash function can't be written. Should those exist? Should `/ 0` be a panic or a compile error when the divisor is a literal? And how will the "unless it is proven to fit" part of the spec ever be reached, since it needs the ensures from `trust-spec.md`?

## 4. Making decisions and repeating

```gruv
// exit: 55
proc main() @i32 {
    let mut a = 0;
    let mut b = 1;
    let mut i = 0;
    while i < 10 : (i += 1) {
        let next = a + b;
        a = b.copy();
        b = next.copy();
    }
    return a.copy();
}
```

`if` takes a condition without parentheses and always needs braces. `else if` works. `while` can have a step after a `:`, which runs after every pass, including after a `continue`. (That is why the compiler emits a C `for`.) `break` and `continue` work as you expect.

```gruv
// exit: 7
proc main() @i32 {
    let mut i = 0;
    let mut sum = 0;
    while true : (i += 1) {
        if i == 4 {
            break;
        } else if i == 1 {
            continue;
        }
        sum += i;      // 0 + 2 + 3, plus 2 below
    }
    return sum + 2;
}
```

The condition must be a `bool`. Numbers are not truthy.

```gruv
// error: expected `bool`, found `i32`
proc main() @i32 {
    let n = 1;
    if n {
        return 1;
    }
    return 0;
}
```

There is no `for` yet. The spec's `for (&xs) |x|` needs collections.

## 5. Procs

```gruv
// exit: 120
proc factorial(n: @u32) @u32 {
    if n < 2 {
        return 1;
    }
    return n * factorial(n - 1);
}

proc main() @i32 {
    if factorial(5) == 120 {
        return 120;
    }
    return 1;
}
```

- A proc declares the type it returns after its parameters, and nothing if it returns nothing.
- Parameters are read-only, like every `let`. A variable is passed with what you want done to it: `@n` to give it away, `n.copy()` to keep it (flag 4). A fresh value like `n - 1` or `5` needs neither. There is no `mut` on a parameter yet, except as part of `@mut` (chapter 9).
- A proc that returns a value must return on every path. The compiler checks that.
- Procs can be used before they are written. Order doesn't matter in a file.

A function is a `func` or a `proc`, and the keyword is always written. **A `func` is pure and a `proc` may do anything.** A `func` may call only other funcs and `raw` functions, and it takes `@`, `@mut` and `&` parameters but no `&mut`. A proc can call both, and `main` is a proc.

```gruv
// exit: 9
func square(n: @i32) @i32 {
    return n * n;
}

proc main() @i32 {
    return square(3);
}
```

A `func` that calls a proc is `E0367`, a `func` that takes `&mut` is `E0368`, and `main` written as a `func` is `E0369`. A func that wants to change a value is given it with `@mut` and hands it back.

> **⚑ Flag 4 (decided): numbers follow the same rule as everything else.** `.copy()` turns a `@T` or a `&T` into a new `@T` for any `T` that has `Copy`, and numbers have it built in. So `factorial(n)` with a variable is an error, `factorial(@n)` moves `n` and `factorial(n.copy())` keeps it. A `&i32` is read through by operators (`n + 1`) and `n.copy()` reads it out. Operators and conditions read in place and need neither (`n * factorial(n.copy() - 1)`).

> **⚑ Flag 5 (decided and built): a type is never written bare.** `@u32` for an owned parameter, field or `let` annotation, `&u32` for a borrow, `#T` for a frozen value, for a number too (`E0417`). The mark is noise on a number, and it is there so nobody has to know a default. A type parameter (`a: T`) is the exception, since the argument it stands for has its own mode, and so is a pointer (`*c::void`) until a second kind of pointer is decided.

> **⚑ Flag 18 (decided and built, apart from what is open): `func` and `proc`.** A `func` is pure: it calls only other funcs and `raw` functions, takes no `&mut`, cannot allocate (a caller passes in an owned value with room, and the func changes it and hands it back), and reads no mutable global. A `proc` can do anything, and a func can be used where a proc is expected, never the reverse. The V0 compiler checks the call rule (`E0367`) and the `&mut` rule (`E0368`); nothing allocates or has global state yet, so the rest has nothing to check. Writing through a `&` borrow was already an error. Open: `&mut` in a func, how a func used in a tag is known to end, which kind a closure or an ability function is, whether a func may take a proc as an argument, and whether a panic is an effect (I assumed not). The V0 compiler has no function values, so "a func where a proc is expected" is only the call rule, and `main` has to be a `proc`.

> **⚑ Flag 19 (proposal): tags are written in brackets after the type.** `@u8[<= 64]` says what is known about a value, and `[P -> Q]` says that P holds at the call and Q at the return, with `was(x)` for the value at the call. They replace the `ensure` and `after` of the first sketch, and `trust-spec.md` has the rules. Nothing of it is built, which is why `get(xs, i)` is not checked yet.

## 6. Structs

A struct groups fields. Each field states what it holds with `@`, which means it owns the value.

```gruv
// exit: 7
struct Point {
    x: @i32,
    y: @i32,
}

proc main() @i32 {
    let p = Point { x: 3, y: 4 };
    return p.x + p.y;
}
```

- A literal names every field exactly once, in any order. It is checked: a missing field, an unknown field and a field set twice are errors, and so is a value of the wrong type.
- Struct names start with an uppercase letter. A struct has at least one field.
- In C a struct is passed by value, and that is what the compiler emits: `Point` becomes a C `struct` with fields named `f_x` and `f_y`.
- A field that holds a number is read like a variable: `p.x + p.y`.

What you can't do is use the struct itself as a bare value:

```gruv
// error: `p` holds a `Point`: write `@p` to move it, `&p` to borrow it or `p.copy()` to copy it
struct Point {
    x: @i32,
}

proc show(p: @Point) @i32 {
    return p.x.copy();
}

proc main() @i32 {
    let p = Point { x: 1 };
    return show(p);
}
```

The next three chapters are about the three ways out of that error.

> **⚑ Flag 6 (decided): the Rust approach.** Uppercase struct names are good, and a literal in the header of an `if` or `while` needs parentheses, as in Rust.

> **⚑ Flag 7 (decided in direction): empty structs the Rust way.** A marker type will be allowed, with a hidden byte in the C. Not built yet, so it is still an error.

> **⚑ Flag 8 (decided in direction): `==` through an ability.** Like Rust's traits, `Point has Eq;` will make `==` work, with `has Ord`, `has Hash` and so on after it. Not built yet, so `==` on a struct is still an error. Open: which abilities exist, which are generated, and what they require of the fields.

## 7. Writing to a struct

Everything is immutable by default, and writing to a struct takes two permissions: the value must be writable, and the field must be `mut`.

```gruv
// exit: 9
struct Point {
    x: @mut i32,
    y: @i32,
}

proc main() @i32 {
    let p = mut Point { x: 3, y: 4 };
    p.x = 5;
    p.x += p.y;
    return p.x.copy();
}
```

- `let p = mut Point { .. }` makes the value writable. It is the **value** that is writable, not the name.
- `x: @mut i32` marks the field. `y` has no `mut`, so `p.y = 1` would be an error even though `p` is writable.
- For fields inside fields, every field on the way has to be `mut`. Chapter 11 has an example.

Now the odd part. `let mut` is a different permission: it allows assigning a **new value** to the name, and says nothing about the fields.

```gruv
// error: `p` is read-only here
struct Point {
    x: @mut i32,
}

proc main() @i32 {
    let mut p = Point { x: 1 };
    p.x = 2;
    return 0;
}
```

```gruv
// exit: 5
struct Point {
    x: @i32,
}

proc main() @i32 {
    let mut p = Point { x: 1 };
    p = Point { x: 5 };          // replacing the whole value is what `let mut` allows
    return p.x.copy();
}
```

> **⚑ Flag 9 (decided): two things, on purpose.** `let mut p = Point {..}` means the value of `p` can change, as a whole: `p = Point {..}`. `let p = mut Point {..}` means the point can change, so `p.x = 1` works. The compiler's message should say that instead of just "read-only", which I'll do.

## 8. Lending with `&`

A proc that only reads a struct takes `&Point`. A proc that changes it takes `&mut Point`. The caller says the same thing at the call.

```gruv
// exit: 14
struct Counter {
    value: @mut i32,
}

proc add(c: &mut Counter, amount: @i32) {
    c.value += amount;
}

proc add_twice(c: &mut Counter, amount: @i32) {
    add(c, amount.copy());          // c is already a borrow, so it is passed on as it is
    add(c, amount.copy());
}

proc read(c: &Counter) @i32 {
    return c.value.copy();
}

proc main() @i32 {
    let c = mut Counter { value: 0 };
    add(&mut c, 3);
    add_twice(&mut c, 4);
    return read(&c) + 3;
}
```

- `&c` is a read-only borrow, `&mut c` a writable one. A parameter of type `&T` is a pointer in the C code, and the call passes its address.
- To write through `&mut c`, `c` has to be writable: `let c = mut ...`, an `@mut` parameter or a `&mut` parameter. A `&c` of anything is fine.
- A borrow that you hold can be passed on. A `&mut` borrow can't be passed where a `&` is wanted without writing `&c`.
- Several `&mut` to the same value in one call are allowed, as the spec says: ownership manages lifetimes, not exclusive access.

```gruv
// exit: 3
struct Counter {
    value: @mut i32,
}

proc twice(a: &mut Counter, b: &mut Counter) {
    a.value += 1;
    b.value += 2;
}

proc main() @i32 {
    let c = mut Counter { value: 0 };
    twice(&mut c, &mut c);       // the same counter twice, and that is allowed
    return c.value.copy();
}
```

```gruv
// error: `p` is read-only here
struct Point {
    x: @mut i32,
}

proc poke(p: &mut Point) {
    p.x = 1;
}

proc main() @i32 {
    let p = Point { x: 1 };
    poke(&mut p);                // p was not made writable
    return 0;
}
```

> **⚑ Flag 10 (decided in direction): borrows will carry where their data lives.** Like Rust, a borrow that outlives its data is an error, because using it would be undefined behavior. Every borrow gets a tag for where its data lives (a stack scope, or the heap) and for how long. Data that is on the heap, or in a scope that outlives the borrow, is fine. Until the keys of `trust-spec.md` exist, a borrow can only live inside a call, so `let view = &c;`, a returned borrow and a borrowed field are errors (`tests/programs/structs_borrow_in_let.gruv` and friends), which is why programs in this book look so flat.

## 9. Giving away with `@`, and copying

`@p` moves a struct into a proc. After that, `p` is gone.

```gruv
// exit: 5
struct Point {
    x: @i32,
    y: @i32,
}

proc sum(p: @Point) @i32 {
    return p.x + p.y;
}

proc main() @i32 {
    let p = Point { x: 2, y: 3 };
    return sum(@p);
}
```

```gruv
// error: `p` was moved and cannot be used
struct Point {
    x: @i32,
}

proc eat(p: @Point) @i32 {
    return p.x.copy();
}

proc main() @i32 {
    let p = Point { x: 1 };
    let a = eat(@p);
    return a + p.x;              // p is gone
}
```

For plain data, a move and a copy look the same in the C code. The difference is only in what the compiler lets you do afterwards.

To keep using a value, copy it. That needs `has Copy`, written after the struct. It is allowed only for pure data: every field must be a number, a `bool`, a `c::` type or another struct that has `Copy`, and a pointer anywhere inside is an error (`E0370`, flag 24). Pure data is worked out from the fields, so there is nothing to declare.

```gruv
// exit: 8
struct Point {
    x: @i32,
    y: @i32,
}
Point has Copy;

proc sum(p: @Point) @i32 {
    return p.x + p.y;
}

proc main() @i32 {
    let p = Point { x: 3, y: 5 };
    let first = sum(p.copy());
    let second = sum(p.copy());
    return first + second - 8;
}
```

**`#a` freezes a value of pure data.** It gives `a` away and gives back a frozen `#T`, which nothing can write, so it is passed by its bare name as often as you like. A parameter and a field can have the type `#Config`, and in C it is the plain value, passed by value.

```gruv
// exit: 30
struct Config {
    x: @mut i32,
    y: @i32,
}
Config has Copy;

func total(c: #Config) @i32 {
    return c.x + c.y;
}

proc main() @i32 {
    let data = Config { x: 4, y: 11 };
    let config = #data;            // data is gone
    let mine = mut config.copy();  // a new value, which can be written
    mine.x = 0;
    return total(config) + total(config) + mine.x;
}
```

- Only an owned variable, or a fresh value, of pure data can be frozen. A struct with a pointer in it is `E0370`, a borrow, a field or a value that is frozen already is `E0371`, and a value that still has a borrow in the same call is moved and used at once (`E0346`). A borrow turns into an owner with `.copy()`: `#p.copy()`.
- A frozen value is read and passed by its name. `@config`, `&config` and `&mut config` are `E0372`, and any write is `E0349`. There is no `&#`.
- `config.copy()` needs `has Copy`, as everywhere, and gives an owned `Config`. What is read out of a frozen struct is frozen too: `outer.inner` is a `#Inner`, and `outer.y` is a number.
- A function that takes `#Config` is not given a `Config` and the other way round: `use_it(@data)` is a mismatch, `E0312`.

`@mut p` moves a value and asks for write access along the way. A parameter written `@mut Counter` can then change its own copy.

```gruv
// exit: 10
struct Counter {
    value: @mut i32,
}

proc bumped(c: @mut Counter) @i32 {
    c.value += 10;
    return c.value.copy();
}

proc main() @i32 {
    let c = Counter { value: 0 };
    return bumped(@mut c);
}
```

The compiler follows moves through the whole proc:

- A value moved in one branch of an `if` is moved afterwards, unless that branch always leaves with `return`, `break` or `continue`.
- A variable declared outside a loop can't be moved in the loop, because the next pass would use it again, unless the loop always ends there.
- Assigning a new value to a `let mut` variable brings it back.

```gruv
// exit: 9
struct Point {
    x: @i32,
}

proc eat(p: @Point) @i32 {
    return p.x.copy();
}

proc main() @i32 {
    let mut p = Point { x: 4 };
    let first = eat(@p);
    p = Point { x: 5 };          // a new value, so p is back
    return first + eat(@p);
}
```

```gruv
// exit: 3
struct Point {
    x: @i32,
}

proc eat(p: @Point) @i32 {
    return p.x.copy();
}

proc main() @i32 {
    let p = Point { x: 3 };
    let mut i = 0;
    let mut got = 0;
    while i < 5 : (i += 1) {
        if i == 2 {
            got = eat(@p);       // moved, and then the loop ends, so this is fine
            break;
        }
    }
    return got.copy();
}
```

```gruv
// error: `p` is moved in a loop
struct Point {
    x: @i32,
}

proc eat(p: @Point) @i32 {
    return p.x.copy();
}

proc main() @i32 {
    let p = Point { x: 1 };
    let mut i = 0;
    while i < 2 : (i += 1) {
        let a = eat(@p);         // the second pass would use it again
    }
    return 0;
}
```

Arguments, operands and the fields of a struct literal run from left to right, always. C leaves that order to the compiler, so Gruv writes it into the C it generates, with temporaries where it matters (`tests/programs/order_*.gruv` show it). One more rule: a variable that is moved by one argument can't be used by another, even though the order is defined. That is stricter than it has to be (`HOLES.md`).

```gruv
// error: `p` is moved and used in the same call
struct Point {
    x: @i32,
}

proc both(a: &Point, b: @Point) @i32 {
    return a.x + b.x;
}

proc main() @i32 {
    let p = Point { x: 1 };
    return both(&p, @p);
}
```

> **⚑ Flag 11: a value moved on only some paths.** If a branch moves `p` and the other doesn't, the compiler treats `p` as moved afterwards, which is safe. (The compiler finds this by following every path of a proc, with a join where paths meet. A path that ends in `return`, `break` or `continue` doesn't count at the join.) That is fine while everything is plain data. When values own memory, the spec's rule is "freed, moved or leaked on every path", and the compiler takes the error at the join: an owner that is freed on some paths only is `E0400`, and using it after is `E0344` or `E0401` (flag 45). Do you want the language to ever have the hidden flag?

> **⚑ Flag 12: moving out of a field.** `@p.stats` is an error today. The spec allows moving a field out of a `&mut` if it is put back before the function ends, and for an owner it would leave a half-moved struct. I didn't want to invent the rules, so for plain data the answer is `.copy()`. See `HOLES.md`.

## 10. Methods

A proc whose first parameter is a struct from its own file can be called with a dot. The first parameter decides how the receiver is passed.

```gruv
// exit: 11
struct Counter {
    value: @mut i32,
}

proc bump(c: &mut Counter) {
    c.value += 1;
}

proc get(c: &Counter) @i32 {
    return c.value.copy();
}

proc finish(c: @Counter) @i32 {
    return c.value * 2;
}

proc main() @i32 {
    let c = mut Counter { value: 4 };
    c.bump();                    // bump(&mut c)
    c.bump();
    let now = c.get();           // get(&c)
    return now + @c.finish() - 6 - 1;   // finish(@c): the @ shows that c is given away
}
```

- A `&` or `&mut` receiver is borrowed for you. `&mut` still needs write access.
- A method that takes ownership has to be called with `@` in front, so a move is never hidden: `@c.finish()`. Without it the compiler says so.
- The method is looked up in the file that defines the struct, and that file must be imported when it is another file.
- `.copy()` is built in and is not a method.

```gruv
// error: `finish` takes ownership, write `@`
struct Counter {
    value: @i32,
}

proc finish(c: @Counter) @i32 {
    return c.value.copy();
}

proc main() @i32 {
    let c = Counter { value: 1 };
    return c.finish();
}
```

> **⚑ Flag 13: smaller method questions.** (a) You can't call `@mut c.method()` yet, so a method can't ask for write access when it consumes the receiver; call it as a proc. (b) A user proc named `copy` can't be called with a dot, because the built-in wins. (c) Calling a method on a value from a file you did not import is an error today, which the spec doesn't say either way.

## 11. Structs inside structs

A struct can hold other structs by value. Writing through the outer one needs `mut` on every field on the way.

```gruv
// exit: 6
struct Stats {
    level: @mut i32,
    strength: @i32,
}
Stats has Copy;

struct Player {
    id: @i32,
    stats: @mut Stats,
}

proc level_up(player: &mut Player) {
    player.stats.level += 1;     // stats is mut, level is mut: ok
}

proc power(player: &Player) @i32 {
    return player.stats.level * player.stats.strength;
}

proc main() @i32 {
    let player = mut Player { id: 1, stats: Stats { level: 1, strength: 3 } };
    level_up(&mut player);
    return power(&player);
}
```

```gruv
// error: field `level` of `Stats` is not `mut`
struct Stats {
    level: @i32,
}

struct Player {
    stats: @mut Stats,
}

proc main() @i32 {
    let p = mut Player { stats: Stats { level: 1 } };
    p.stats.level = 2;
    return 0;
}
```

A struct can't contain itself, directly or through others, because it would be infinitely large:

```gruv
// error: `A` contains itself
struct A {
    b: @B,
}

struct B {
    a: @A,
}

proc main() i32 {
    return 0;
}
```

(That is where `@*T`, a heap pointer, comes in later.)

A bigger program that uses all of this is in `examples/stats.gruv`.

> **⚑ Flag 14: how much `mut` it takes.** To change `player.stats.level` you write `mut` on the `stats` field, on the `level` field, and on the value. The spec says "without field `mut`, nothing stored inside it can change", and I implemented that. It is safe and explicit, and it is also three places to remember. Is that the price you want, or should a `mut` field of a struct type make the inner fields follow their own `mut`?

## 12. Enums and `match`

An enum is a value that is one of several variants, and a variant can hold data. A variant is always written with the enum's name, both when it is made and when it is looked at.

```gruv
// exit: 12
enum Shape {
    Circle(@i32),
    Rect(@i32, @i32),
    Empty,
}

func area(shape: &Shape) @i32 {
    match shape {
        Shape::Circle(radius) => { return 3 * radius.copy() * radius.copy(); }
        Shape::Rect(width, height) => { return width.copy() * height.copy(); }
        Shape::Empty => { return 0; }
    }
}

proc main() @i32 {
    let a = Shape::Rect(3, 4);
    let b = Shape::Empty;
    return area(&a) + area(&b);
}
```

An enum is stored as a tag and a union of what each variant holds, by value, so it is copied and moved like a struct. A variant's data is written `T` or `@T`, which are the same, and a number variable is marked as everywhere else (`Shape::Circle(r.copy())`). Enum and variant names start with an uppercase letter, an enum needs a variant, and it cannot hold itself. In the C it is `gs_file__Shape`, with the tags `gt_file__Shape__Circle` and its data in `.as.Circle._0`, `._1` and so on.

**`match` looks at one variable or field, and what it writes after `match` decides what the arms get.** `match &shape` (or a `shape` that is already a borrow, as above) borrows: the names in a pattern are borrows of the data, read like any `&` parameter. `match @shape` gives the value away, and the names own what they take, so a name that holds a struct can be moved on, and not twice:

```gruv
// exit: 7
struct Point {
    x: @i32,
    y: @i32,
}

enum Item {
    At(@Point),
    Nowhere,
}

proc sum(p: @Point) @i32 {
    return p.x + p.y;
}

proc main() @i32 {
    let item = Item::At(Point { x: 3, y: 4 });
    match @item {
        Item::At(p) => { return sum(@p); }
        Item::Nowhere => { return 0; }
    }
}
```

After `match @item`, `item` is moved, and using it is the usual error (`E0344`). A `_` in a pattern takes a value without naming it. `match` has to name every variant exactly once, and leaving one out is an error that says which (`E0381`, `E0382`):

```gruv
// error: this `match` does not cover `Shape::Square`, `Shape::Empty`
enum Shape {
    Circle(@i32),
    Square(@i32),
    Empty,
}

proc main() @i32 {
    let a = Shape::Empty;
    match &a {
        Shape::Circle(r) => { return r.copy(); }
    }
    return 0;
}
```

`if value is Variant(names) { } else { }` is the short form for one variant. The names are only there in the first block:

```gruv
// exit: 5
enum Shape {
    Circle(@i32),
    Empty,
}

proc main() @i32 {
    let a = Shape::Circle(5);
    if &a is Shape::Circle(r) {
        return r.copy();
    } else {
        return 0;
    }
}
```

While the arms of a borrowing `match` (or the block of a borrowing `if ... is`) run, the data is borrowed, so the variable cannot be moved or written to there (`E0384`). After the `match` it can:

```gruv
// error: `a` is borrowed by the `match` or `is` it is in
enum Shape {
    Circle(@i32),
    Empty,
}

proc eat(s: @Shape) { }

proc main() @i32 {
    let a = Shape::Circle(1);
    match &a {
        Shape::Circle(r) => { eat(@a); }
        Shape::Empty => { }
    }
    return 0;
}
```

An enum whose variants hold only pure data is pure data: it can `has Copy` (the data has to have it too) and be frozen with `#`, and a frozen enum is matched by its name, with the data frozen too. Another file reaches a `pub enum` as `shapes::Shape::Circle(1)`, in a pattern as well. A bigger program is in `examples/shapes.gruv`.

> **⚑ Flag 27 (default taken): a variant can hold several values.** `Rect(i32, i32)` is made with two values, matched with two names by position, and shows as `._0` and `._1` in C. The spec's example has one value for each variant. A struct as the single value does the same job, so this is easy to take back.

> **⚑ Flag 28 (default taken): `match` has no catch-all arm.** Every variant is named once, and one that is left out is `E0381`. The spec's `_` only ignores a value in a pattern. Whether `_ =>` or `? (rest)` takes the rest, and what that does to code that grows a variant, comes with generics.

> **⚑ Flag 29 (default taken): `match` and `if ... is` are statements.** An arm is a block, or one statement (`return`, `break`, `continue`, an assignment or a call) followed by a comma, as in the spec's `Result::Ok(file) => file.print(),`. Giving a value (`let x = match ..`) is not built.

> **⚑ Flag 30 (default taken): what is looked into is a variable or a field.** `&value`, `@value`, a borrow that was passed in (`match shape`), or a frozen value by its name. A bare owned variable is `E0341` as anywhere. `&mut value` and `@mut value` (matching and changing the variant) and the result of a call are `E0383`. A field cannot be moved out, so `match @a.b` is `E0348`. With `@` of a call, `let` it first.

> **⚑ Flag 31 (default taken): a borrowing `match` locks the variable.** Inside the arms it cannot be moved, assigned or borrowed with `&mut`, and a field of it cannot be written (`E0384`), because the names are borrows that last past one call and the checker has no way yet to see that the data they point at is still there. This is stricter than it needs to be, and goes away with the keys for borrows that last.

> **⚑ Flag 32 (default taken): `if @value is ..` moves `value` on both branches.** The `else` cannot use it, since what is left (the spec's `? (rest)`) is not built, and a consumed value that was not taken apart would never be freed. If the enum holds a pointer, the `else` owns the value again so it can be freed or moved (flag 48).

> **⚑ Flag 33 (default taken): a `pub enum` is open, and `==` is not allowed.** Whoever can see the enum can make and match its variants, as with Rust's enums, because the data of a variant has no privacy of its own. `==` on an enum is an error (a bare variable is `E0341`, a borrow is `E0313`), like on a struct, until `has Eq` exists. A proc whose first parameter is an enum of its own file is called with a dot, like a struct's method.

## 13. Generics

A struct, an enum or a proc can take type parameters, written in `<..>` after its name. The compiler makes one copy of it for each list of types that the program uses (monomorphization), so there is no cost at run time and the C has no generic code.

```gruv
// exit: 7
struct Pair<A, B> {
    first: A,
    second: B,
}

enum Opt<T> {
    Some(T),
    None,
}

proc main() @i32 {
    let p = Pair { first: 3, second: true };
    let q: @Opt<@i32> = Opt::None;
    let r = Opt::Some(4);
    if &q is Opt::None {
        match &r {
            Opt::Some(n) => { return p.first + n.copy(); }
            Opt::None => { return 0; }
        }
    }
    return 1;
}
```

The arguments are worked out from what is built (`Pair { first: 3, second: true }` is a `Pair<i32, bool>`), from the type that is expected (`let q: Opt<i32> = Opt::None;`, a return type, a parameter) and from the arguments of a call. A parameter that nothing fixes is `E0387`, and it is written out: `Opt<i32>::None`, `Pair<u8, bool> { .. }`, `nothing<bool>()`. The wrong number of arguments is `E0385`. A bare `<` is still a comparison: `a < b && c > d` is not read as type arguments, because `<types>` only counts when a `(`, a `::` or a struct literal follows the `>`.

A generic proc takes its type from its arguments:

```gruv
// exit: 5
proc keep<T>(a: T) T {
    return a;
}

proc size<T>(p: &Pair<T, T>) @i32 {
    return 2;
}

struct Pair<A, B> {
    first: A,
    second: B,
}

proc main() @i32 {
    let p = Pair { first: 1, second: 2 };
    let x = keep(3);
    return size(&p) + x;
}
```

The body of a generic proc is checked once, as it is written, with `T` standing for a type nothing is known about: it has no fields, no operators and no `.copy()`, it is not pure data, and a bare `a: T` is passed on by its name and moves. That is why `keep` can return `a` without an `@`. It is then checked again for each type it is called with, which gives the C. Another file calls a `pub` generic proc, and its instances are built in the file that defines it.

An instance is pure data when its fields are, so `Pair<i32, i32>` can be frozen with `#` and `Pair<i32, *c::void>` cannot (`E0370`). `Pair<A, B> has Copy;` gives `Copy` to every instance, and an instance that is not pure data (`Pair<i32, *c::void>`) is `E0370` where it is used.

`Maybe<T>` and `Result<T, E>` are generic enums that need no import:

```gruv
// exit: 3
proc find(key: @i32) @Maybe<@i32> {
    if key == 1 {
        return Maybe::Some(3);
    }
    return Maybe::None;
}

proc halve(n: @i32) @Result<@i32, @i32> {
    if n % 2 == 0 {
        return Result::Ok(n / 2);
    }
    return Result::Err(n.copy());
}

proc main() @i32 {
    let a = find(1);
    let b = halve(5);
    match &b {
        Result::Ok(n) => { return 0; }
        Result::Err(e) => {
            if &a is Maybe::Some(n) {
                return n.copy();
            }
        }
    }
    return 1;
}
```

A bigger program with a lookup and a chain of two steps is `examples/generics.gruv`.

> **⚑ Flag 35 (default taken): a type argument is a plain type.** `T` or `@T`. A borrow (`&T`, `&mut T`), `@mut` or a frozen `#T` as an argument (`List<&String>`) is `E0386`. The spec leaves how a borrow can be an argument to the keys, which are not built.

> **⚑ Flag 36 (default taken): `has Copy` on a generic type is for every instance.** `Pair<A, B> has Copy;` names the parameters (`E0392` if it does not), and each instance that is used has to be pure data (`E0370`). The spec's `Maybe<i32>` is `Copy` while `Maybe<String>` is not, which needs the clause to be asked per instance. Not built.

> **⚑ Flag 37 (default taken): no bounds.** `<T has Clone>` is read and gives `E0390`. The abilities are the next step, so generic code cannot compare, copy, print or add two `T`.

> **⚑ Flag 38 (default taken): a bare type parameter is owned and passed by name.** `a: T` is not `@T`: it moves when it is passed on by its name, as the spec says of a plain `T`, and a borrow of a `T` is written `&T`. At a call, `keep(&x)` for `a: T` is `E0343` as it is for any bare parameter.

> **⚑ Flag 39 (default taken): a generic is built from its use, and capped.** An instance made of itself without end (`struct Grow<T> { deeper: Grow<Pair<T, T>> }`) is `E0391`, after 48 levels or 4096 instances. A `raw` proc cannot be generic (`E0393`): its C text is the same for every type.

> **⚑ Flag 40 (default taken): C names of instances.** `Pair<i32, bool>` is `gs_mod__Pair_Li32_bool_R`, and the proc `keep<i32>` is `g_mod__keep_Li32_R`. The `gruv c` tool finds them by the name `Pair` or `keep`. A user type whose name looks like one of these is a C name clash that the C compiler reports.

> **⚑ Flag 41 (default taken): `Maybe` and `Result` are written in Gruv, inside the compiler.** They are `pub enum Maybe<T> { Some(T), None }` and `pub enum Result<T, E> { Ok(T), Err(E) }` in `src/check/declare/prelude.gruv`, read as a module called `gruv` (no file can have that name), and a name that is not found is looked up there last, so a type of your own called `Maybe` wins. The spec says `Maybe` and `Result` are in the language: it does not say where they are written. Open: whether they move to a standard library file.

> **⚑ Flag 42 (default taken): `Maybe` and `Result` have no methods.** `.is_some()`, `.is_none()`, `.is_ok()`, `.is_err()` and `.map` are not built: they need a closure (`map`), and the rest are written with `match` or `if ... is`.

> **⚑ Flag 43 (built in part): `?`, handler blocks and `out` are built for `Maybe` and `Result`; `? (rest)` on a loop or an `is`, narrowed enums and `?` on an enum of your own are not.** The pieces that the spec left to the builder are flags 50 to 55. Still open, and what is missing for each: (1) `value is Shape::Circle(radius)? (rest) { .. }` and a custom enum with `?`: the spec has `is` as a statement that binds `radius` for the code after it, and nothing says where `radius` lives, what the block gives (it has no `out`) or what "success" is for an enum with three variants. (2) A narrowed enum, the type of what is left when more than one variant remains: the spec says it is inferred and cannot be written, but nothing says how `match rest` is checked against the variants it was narrowed to, or what widening it back does to the ownership of the data. (3) `? (rest)` after a `for` over `@`: loops over collections are not built. (4) `&user.manager?`, a borrow of the data inside a value: it waits for borrows that last. `E0410` says so for a value that is not a `Maybe` or a `Result`. `match` on `Maybe` and `Result` does everything that is not built.

> **⚑ Flag 44 (default taken): type arguments are worked out, and `Maybe::None` alone is `E0387`.** The spec's `let a = Maybe::None;` has nothing to work `T` out from. It is written `let a: Maybe<i32> = Maybe::None;` or `Maybe<i32>::None`.

### `?`: passing a failure up

`value?` is the data of the `Some` or the `Ok` of `value`, and if `value` is a `None` or an `Err` it ends the proc right there with the same `None` or the same `Err`. So the proc has to return a `Maybe` (for a `Maybe`) or a `Result` with the same error type (for a `Result`). The success type does not have to be the same.

```gruv
// exit: 0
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

proc code(r: @Result<@i32, @i32>) @i32 {
    match @r {
        Result::Ok(v) => {
            return v.copy();
        }
        Result::Err(e) => {
            return e + 100;
        }
    }
}

proc main() @i32 {
    if code(quarter(12)) != 3 {
        return 1;
    }
    return code(quarter(6)) - 103;
}
```

A `?` is a way out of the proc like `return` is, so everything the proc still owns there has to be freed, moved or leaked on that path, and the `defer`s run (flag 51). A `?` can be in the middle of an expression: `f(g()?, h()?)` runs `g`, then `h`, then `f`, as always from left to right, and stops at the first failure. If a value that was built earlier in the same expression is still held when a `?` could return, nobody would free it, so that is `E0412` (flag 52).

`value? { .. }` handles the failure in a block of your own instead. The block ends with `out value;`, which is the value of the whole `?`, or it leaves with `return`, `break` or `continue`. `value? (name) { .. }` also gives the block the failure, which it owns (flag 53).

```gruv
// exit: 0
proc lookup(key: @i32) @Maybe<@i32> {
    if key == 1 {
        return Maybe::Some(10);
    }
    return Maybe<@i32>::None;
}

proc failing(n: @i32) @Result<@i32, @i32> {
    return Result::Err(n.copy());
}

proc main() @i32 {
    let a = lookup(1)? {
        out 0;
    };
    let b = lookup(2)? {
        out 20;
    };
    let c = failing(5)? (reason) {
        out reason + 100;
    };
    let mut i = 0;
    while i < 3 {
        let n = lookup(i.copy())? {
            break;
        };
        i += 1;
    }
    return a + b + c - 135 + i - 0;
}
```

> **⚑ Flag 50 (default taken): `?` is for `Maybe` and `Result`, and the proc returns the same kind with the same error.** `?` on a `Maybe` needs a proc that returns a `Maybe`, on a `Result` one that returns a `Result` whose error type is the very same type: nothing is converted (`E0411` otherwise, and the message says which). The spec says "a compatible error", and conversion between errors needs an ability to convert, which is not built. `?` on a number or on an enum of your own is `E0410`.

> **⚑ Flag 51 (default taken): `?` is one more exit, checked like a `return`.** The checker splits the path at the `?` into the failure and the success. On the failure path every owner that is still owned is an error (`E0400`, naming the `?` as the exit), unless it was freed, moved or leaked before it or a `defer` does it, and the `defer`s run in reverse order exactly as for a `return` (flag 49), with `defer (&output)` knowing that the value is the `Err` or the `None`. The failure itself moves into the returned value. A `?` in a `func` follows the rules of a `func`. A `?` (or a handler block) inside a deferred block is `E0407`, which is stricter than the spec asks for a handler that only gives a value.

> **⚑ Flag 52 (default taken): a `?` after a held owner in the same expression is `E0412`.** In `take(make(), count()?)` the `Buf` that `make()` built is held by nobody while `count()` runs, so if it fails the `Buf` leaks. The simplest safe rule: when a later operand of a call, a struct literal or a variant has a `?` in it, no earlier operand may be of a type that owes a free. Bind the earlier value to a variable with `let` and the exit knows about it. Operands that are numbers or other pure data are fine, and the order of evaluation is kept (an earlier operand that calls runs first, and its value is stored before the `?` can return).

> **⚑ Flag 53 (default taken): the handler block.** `out` is a statement of the block, written `out value;`, and it is a word only when a value follows (a variable called `out` still works). The block must end every path in `out`, `return`, `break` or `continue` (`E0413`), and what it owns when it ends is freed, moved or leaked as for any block. `out` runs the `defer`s written inside the block, like a `break` does. `(name)` binds the failure as an owner of the block, so `? (b) { @b.free(); out 0; }` frees it, and leaving it out for a failure that owes a free is `E0403`. `(name)` on a `Maybe`, whose `None` holds nothing, is `E0416`, and `_` throws the failure away only if it owes nothing. `out` outside a handler is `E0414`. A handler block in the header of a `while` is `E0415`, because the header is run on every pass and a `break` there is not the loop's of the body. Where a `{` after a `?` in an `if`, `while` or `match` header would be the body, the handler is written in parentheses, as the spec says.

> **⚑ Flag 54 (default taken): `?` takes a value, so a variable is written `@r?`.** The prefix of `@r?` applies to the whole `r?`, and it reads as the move of `r`, as `@x.free()` does. `r?` of an owned variable is `E0341` like any other use of a name without its mode, and a `?` on a call needs nothing. A `?` as a whole statement (`check()?;`) throws the success away, which is `E0403` if it owes a free.

> **⚑ Flag 55 (default taken): `gruv diff` counts the `?` of a body.** A body that gains or loses a `?` (with or without a handler block) is `try_added` or `try_removed`, since each one is a way out of the proc that is not a `return`.

## 14. More than one file

Each file is a module. A file brings in another with `import`, and everything in the other file is private unless it is `pub`.

`player.gruv`

```c
pub open struct Position {
    x: @i32,
    y: @i32,
}

pub struct Player {
    level: @mut i32,
    strength: @i32,
}

pub proc new(level: @i32, strength: @i32) @Player {
    return Player { level: level.copy(), strength: strength.copy() };
}

pub proc level_up(player: &mut Player) {
    player.level += 1;
}

pub proc power(player: &Player) i32 {
    return player.level * player.strength;
}
```

`main.gruv`

```c
import player;

proc main() i32 {
    let hero = mut player::new(3, 4);
    hero.level_up();
    let spot = player::Position { x: 1, y: 2 };
    return hero.power() + spot.x + spot.y;      // 16 + 3
}
```

(This program is `tests/programs/structs_modules/`, and it exits with 19.)

- A struct from another file is written `player::Player`, and its procs are called `player::new(..)`. Methods work with a dot as long as the file is imported.
- Fields of a struct are private to the file that defines it. `open struct` makes them visible wherever the type is, which suits plain data like `Position`.
- A literal needs all fields to be visible, so a struct with private fields is made by a `pub proc` of its own file (`player::new`).
- A `pub proc` can't show a private type in its signature. Neither can the fields of a `pub open struct`.

```gruv
// error: `pub` `make` shows the private type `Point`
struct Point {
    x: @i32,
}

pub proc make() @Point {
    return Point { x: 1 };
}

proc main() i32 {
    return 0;
}
```

Imports are not passed on: if `a` imports `b`, a file that imports `a` still has to import `b` to use it. Two files can import each other.

## 15. Raw: dropping down to C

`raw` is where the compiler stops reading and you write C. It exists for one job: to port the C standard library into Gruv. Everything above that (strings, lists, maps, the heap) is meant to be plain Gruv on top of a few raw functions, so `raw` should be rare, and easy to find when it is there.

There are two forms, and both are only allowed at the top of a file.

**`raw { .. }` is a copy-paste.** Its text goes into the generated C file as it is, before the procs. It is for `#include`, `#define` and small helper functions. Nothing is imported for you: to use `printf` you write the include yourself.

**A named `raw` is a function whose body is C.** You write the signature in Gruv and the body in C, with no `proc` or `func` in front, and callers use it like any function, from a `func` as well as from a `proc`.

```gruv
// prints: Hello, World
raw {
    #include <stdio.h>
}

raw say_hello() {
    printf("Hello, World\n");
}

proc main() {
    say_hello();
}
```

- The text in the braces is C. The compiler only finds where it ends (it knows C strings, characters and comments, so a `}` in them doesn't count) and the C compiler checks the rest.
- The body is a C function body, so `return` works and the parameters are plain C parameters with the names you gave them.
- **The signature is the contract.** A call goes through the ordinary checker: `@` moves (a second use is an error), `&` and `&mut` borrow. Nothing checks the C text against what the signature promised.

```gruv
// exit: 42
raw twice(n: @i32) @i32 {
    return n * 2;
}

proc main() @i32 {
    return twice(21);
}
```

**Borrows are pointers.** A `&Point` parameter is a `const Point *` in C and a `&mut Point` is a `Point *`, so you write `p->x`. An owned struct is a value, `p.x`. The C compiler enforces the `const`.

```gruv
// exit: 5
struct Counter {
    value: @mut i32,
}

raw bump(c: &mut Counter) {
    c->value += 3;
}

proc main() @i32 {
    let counter = mut Counter { value: 2 };
    bump(&mut counter);
    return counter.value.copy();
}
```

**The `c` namespace uses C's own names.** `c::char` is `char`, `c::int32_t` is `int32_t`, `c::size_t` is `size_t`, and `c::float`, `c::double`, `c::bool`, the `intN_t` and `uintN_t` types and `intptr_t` and `uintptr_t` are there too. C's `int`, `long`, `short`, `signed` and `unsigned` are not, because their size depends on the target, and naming one is a compile error that tells you to use a fixed-width type. If a C function wants an `int`, the raw function takes an `i32` and the C converts at the edge.

The `c::` types are not numbers. You can hold one, pass it, return it and keep it in a field, and there is no arithmetic and no conversion yet. A value of one comes from a raw function, or, for `c::char`, from a string literal.

Gruv's own numbers are the exact-width types: `i32` is `int32_t`, `u8` is `uint8_t`, `usize` is `uintptr_t`, `f64` is `double`. The plan is for them to be written in Gruv on top of the `c::` types, with `Copy`, `Eq` and `Into` written by hand as abilities (`i32 has Eq<i32> { .. }`), the way Rust does it. That waits for abilities with bodies.

**String literals** are a `&c::char` that lives for the whole program, so they can be passed to a raw function or kept in a `let`:

```gruv
// prints: Hello, World
raw {
    #include <stdio.h>
}

raw print(text: &c::char) {
    fputs(text, stdout);
    fputs("\n", stdout);
}

proc main() {
    let greeting: &c::char = "Hello, World";
    print(greeting);
}
```

The escapes are `\n`, `\t`, `\r`, `\0`, `\\` and `\"`, and a literal ends on its line.

**Raw pointers are `*`, and `&` is a different thing.** `&` is a checked borrow, with a tag for where its data lives and for how long, so it can't be kept in a field and can't be freed. `*c::void` is an unchecked `void *`: it can be held, passed, returned and kept in a field, and there is nothing else you can do with it (no arithmetic, no dereference). Only `raw` code looks at what it points to. `*c::char` and the other `c::` types work the same. A pointer is also an owner: it is moved with `@`, lent with `&` (a `&*c::void` is a `void * const *` in C, so a raw function reads the pointer as `*p`) and it has to be freed or leaked before its variable goes out of scope (flag 45). That is enough to wrap the allocator:

```gruv
// exit: 77
raw {
    #include <stdlib.h>
}

raw alloc(bytes: @usize) @*c::void {
    return malloc(bytes);
}

raw release(p: @*c::void) {
    free(p);
}

raw store(p: &*c::void, at: @usize, value: @u8) {
    ((uint8_t *)*p)[at] = value;
}

raw load(p: &*c::void, at: @usize) @u8 {
    return ((uint8_t *)*p)[at];
}

proc main() @i32 {
    let p = alloc(16);
    store(&p, 3, 77);
    let got = load(&p, 3);
    release(@p);
    if got == 77 {
        return 77;
    }
    return 1;
}
```

**Short struct names.** In a file that has any `raw` item, each struct of the file is also available in C under its short name, so a raw function can write `Point` and not `gs_shapes__Point`. If a header you include defines the same name, the C compiler stops at that line and says so. Structs from other files keep the long name.

```gruv
// exit: 6
struct Point {
    x: @i32,
}

raw make(x: @i32) @Point {
    return (Point){ .x = x };
}

proc main() @i32 {
    let p = make(6);
    return p.x.copy();
}
```

**Owning memory: `free`, `leak` and `defer`.** Every pointer owes a `free`. Writing `@p.free()` frees what `p` holds, and `@p.leak()` says on purpose that it is never freed. Either one ends the duty, and so does moving `p` into a proc that frees it or into a struct that is freed later. The checker follows every path of a proc, and a pointer that is still owned where its variable goes out of scope, at a `return`, at a `break` or at the end of the proc is an error (`E0400`), with the line of its last use. Using a value after it was freed, moved or leaked is `E0401` or `E0344`, and a second `free` is the same error.

```gruv
// exit: 5
raw {
    #include <stdlib.h>
}

raw alloc(bytes: @usize) @*c::void {
    return calloc(bytes, 1);
}

raw put(p: &*c::void, value: @u8) {
    *(uint8_t *)*p = value;
}

raw get(p: &*c::void) @u8 {
    return *(uint8_t *)*p;
}

proc main() @i32 {
    let p = alloc(4);
    put(&p, 5);
    let got = get(&p);
    if got == 5 {
        @p.free();
        return 5;
    }
    @p.free();
    return 1;
}
```

Forget the `free` on one path and the program does not compile:

```gruv
// error: `p` owns memory
raw {
    #include <stdlib.h>
}

raw alloc(bytes: @usize) @*c::void {
    return malloc(bytes);
}

proc main() @i32 {
    let p = alloc(4);
    if true {
        @p.free();
    }
    return 0;
}
```

A struct or an enum that holds a pointer owes one too, and is freed, moved or leaked as a whole: `@w.free()` frees every pointer inside it, in field order, and the compiler writes that cleanup in C. Pure data (numbers, `bool`, structs of them) owes nothing, so `free` on it does nothing but move it. A field cannot be moved out and an owner field cannot be given a new value (`E0348`, `E0402`), because that would leave a struct half freed or forget what it held.

`defer` runs a statement or a block at every exit of the block it is written in, last written first, so one `free` covers an early `return` too:

```gruv
// exit: 3
raw {
    #include <stdlib.h>
}

raw alloc(bytes: @usize) @*c::void {
    return malloc(bytes);
}

proc pick(early: @bool) @i32 {
    let scratch = alloc(8);
    defer @scratch.free();
    if early {
        return 3;
    }
    return 4;
}

proc main() @i32 {
    return pick(true);
}
```

`defer (&output) { .. }` also gets a borrow of the value being returned, so the cleanup can look at what is on its way out. It is only allowed in the outermost block of a proc that returns a value (`E0406`), a deferred block cannot `return`, `break` or `continue` out of itself (`E0407`) and cannot hold another `defer` (`E0408`).

> **⚑ Flag 45 (default taken): every pointer is an owner, and there is no non-owning raw pointer.** `*T` and `@*T` are the same type, and a pointer, a struct or enum that holds one and a type parameter all owe a free. Pure data is what is left. This closes the hole of `*c::void` being copied (flag 16, `.copy()` on a pointer is `E0404`), and the price is that a raw function that hands out a pointer into memory it does not own (a `strchr` result, a pointer into a buffer) has no type to give it: it returns `@*c::void` and the program has to treat it as an owner, or keep the result inside `raw`. A `&*c::void` borrow is how a raw function reads a pointer without taking it. Open: whether a second, non-owning pointer type is wanted, and whether it needs the tags of `trust-spec.md`.

> **⚑ Flag 46 (default taken): `free` and `leak` are built-in methods, and `leak` is kept reachable.** `@x.free()` is the C `free` of every pointer in `x`, except that a proc called `free` in the module that defines the type, taking that type first, wins for an explicit call. The generated cleanup of a struct that holds such a type does not call it, so the built-in `free` over it is `E0409`: free the inner value first or leak it. `@x.leak()` stores each pointer in a list that a global points to (`gruv_keep`), so a leak on purpose still shows as reachable to `leaks` and the sanitizers and a real leak does not. Open: whether the generated cleanup should call a user `free` (that needs the call inside generated C), whether `leak` may keep that list, and the spelling `@x.leak()`.

> **⚑ Flag 47 (default taken): no partial moves, no overwriting owners, no discarded owners.** Moving or freeing a field is `E0348`, so a struct is freed, moved or leaked whole. Giving a variable or field that still owns memory a new value is `E0402`, and a call whose result owns memory and is dropped is `E0403`, and so is `_` in a `match` over owning data and a call result used as an operand of an operator (`p == alloc(4)`). A loop that gives an owner a new value, when the owner was freed, moved or leaked before the loop, is `E0402` at the assignment, since the next pass would overwrite the first value. Each would lose a pointer without a word. The cost is that replacing a field, swapping two values and taking one field out of a struct that is about to be freed need a rule that the spec has not written (an `@mut` replace that returns the old value, or a partial move that is tracked per field).

> **⚑ Flag 48 (default taken): the `else` of `if @x is ..` owns the value again if it owes.** Flag 32 said both branches move the value. For an enum that holds a pointer the `else` has to free or move the whole value, since nothing took it apart, so it is owned again there. Pure data stays moved in both. Open: this is a stand-in for `? (rest)`.

> **⚑ Flag 49 (default taken): `defer` is checked again at every exit that runs it.** The body is kept with the names visible where it was written and checked once more at each `return`, `break`, `continue` and block end it runs at, so a `free` in it frees whatever is owned at that exit. A `return` of a value is lowered to a temporary, then the deferred code, then the return of the temporary. When the returned value is a literal variant (`return Result::Ok(x)`), `defer (&output)` knows which variant and skips the arms for the others, which is how the spec's "free on `Err` only" cleanup reads; when the value was built before the `return` it gives no proof, and the pattern is rejected. Open for `?`: a `?` that returns early is one more exit that runs the deferred code with a value whose variant is known, so it can use the same replay, but what `?` hands to `output` and what it does with owners already moved into the failing expression is not written (`HOLES.md`).

**Errors in C text point at your file.** The compiler writes a `#line` directive before every raw text, so the C compiler names the `.gruv` file and the line you wrote. The language compiler never parses the C. The plan for the language server is that inside a raw block it hands completion, hover and errors to a C language server (clangd), pointed at the generated file and mapped back through those `#line` directives.

> **⚑ Flag 15 (open): the shape of the standard library on top of this.** This is my reading of your plan; tell me where it is wrong. (1) The bottom layer is raw functions that each wrap one C function: `malloc`, `free`, `realloc`, `memcpy`, `write`. (2) On top of that, `Box`, `List` and `String` are written in Gruv with no `raw` in them, with the API of Rust's `std`. `str` and `String` wrap a `*c::char` and a length, since a `&` can't live in a field yet. (3) What (2) still needs: an owning type for the raw pointer, so that a `Box` frees what it holds once, and a `&` view of data on the heap that carries a tag (flag 10). The next step would be `Box` and `List` of `u8`, which will show what is missing.

> **⚑ Flag 16 (decided and built): `*c::void` cannot be copied.** `.copy()` on a pointer is `E0404`, a pointer is moved with `@` and has to be freed or leaked. It was open while a double free compiled. See flag 45.

> **⚑ Flag 17 (decided): short names for a file's structs in raw text.** Raw text can write `Point`, because the compiler adds `typedef gs_shapes__Point Point;` for the file's structs. A clash with a header is a loud C error. Open: structs of other files still need the long name, `gs_other__Point`.

> **⚑ Flag 20 (decided and built): a `raw` function has no `proc` in front.** `raw print(text: &c::char) { .. }` is called like any function, and an unnamed `raw { .. }` stays the verbatim block with no parameters. A raw function is trusted and can be called from a `func`, like `unsafe` in Rust: it is the first place to look when something breaks. The old spelling gives `E0204`, which says to drop the `proc`.

> **⚑ Flag 21 (decided and built, apart from what is open): freezing is `#a`, and only for pure data.** `let b = #a;` consumes an owned `a` whose type is pure data (numbers, `bool`, structs made of them), and `b` is passed by its bare name as often as you like, with no frozen borrow and no thawing. Pure data has no heap and nothing to free, so nothing has to be kept alive. A frozen `String` or `List` is not decided. Defaults I took, to change if wrong: a frozen field is never `mut`, so it cannot be replaced either; a number read out of a frozen value is a plain number; a frozen value has no methods that take `&self`, only ones that take `#Self`; and `let mut x = #1; x = #2;` is allowed, since that gives `x` a new value and writes nothing. Open: what generic code writes to ask for pure data, and how the spec's "passed by its bare name" sits next to "nothing is passed as a bare named value".

## 16. What the compiler says no to

A short catalogue. Each of these is a test in `tests/programs/`, and the name of the test is the name of the problem.

| Mistake | Test | Why |
| --- | --- | --- |
| Using a moved value | `structs_use_after_move` | The value is gone. |
| Using a value moved in only one branch | `structs_moved_in_one_branch` | It might be gone. |
| Moving in a loop | `structs_moved_in_loop`, `structs_moved_before_continue_in_loop` | The next pass would use it. |
| Moving what a call also uses | `structs_moved_and_used_in_one_call` | C doesn't order the arguments. |
| Writing to a value that isn't writable | `structs_write_to_immutable_local`, `structs_let_mut_is_not_writable` | Needs `let p = mut ..`. |
| Writing a field that isn't `mut` | `structs_field_not_mut`, `structs_nested_field_not_mut` | Fields opt in. |
| Writing through `&` | `structs_write_through_shared_borrow` | A borrow can't change what it only reads. |
| `&mut` of something read-only | `structs_mut_borrow_of_immutable` | No write access to give. |
| `&` where `&mut` is asked, and the reverse | `structs_shared_borrow_to_mut_param`, `structs_borrow_not_passed` | The call shows what happens. |
| Moving a borrow | `structs_cannot_move_a_borrow` | It is not yours to give. |
| Assigning a borrow | `structs_assign_to_borrow` | It is unclear what that would do. |
| Reading a struct as a bare value | `structs_bare_struct_value` | Say `@`, `&` or `.copy()`. |
| `.copy()` without `has Copy` | `structs_no_copy` | Copying is opt-in. |
| `has Copy` with a field that isn't | `structs_copy_of_non_copy_field` | Only pure data. |
| `has Copy` on a struct that holds a pointer | `pure_data_copy_on_a_pointer_field`, `pure_data_copy_on_a_struct_that_holds_a_pointer` | A pointer is not pure data: both copies would free it. |
| A bare number variable where a value is passed | `numbers_bare_variable_in_a_value_position` | Say `@n` or `n.copy()`. |
| Moving a number, then using it | `numbers_move_gives_the_number_away` | It is gone. |
| `raw` inside a proc, or `pub raw { }` | `raw_inside_a_proc_is_not_allowed`, `raw_block_cannot_be_pub` | It is a top-level item, and only procs are public. |
| `c::int`, `c::long` and the other C types that depend on the target | `raw_unsupported_c_type` | Use `c::int32_t` or a Gruv type, and convert inside the raw code. |
| A string literal anywhere but a `&c::char` parameter or a `let` | `string_literal_as_a_value` | It is a borrow, and borrows can't go further yet. |
| Arithmetic on a `*c::void` | `ptr_has_no_arithmetic` | Only raw code looks at what it points to. |
| Freezing a struct with a pointer, a borrow or a field | `freeze_struct_with_a_pointer`, `freeze_a_borrow`, `freeze_a_field` | Only an owned value of pure data can be frozen. |
| Writing, borrowing or moving a frozen value | `frozen_value_cannot_be_written`, `frozen_value_cannot_be_borrowed`, `frozen_value_cannot_be_moved` | It is passed by its name and nothing else. |
| A `func` that calls a `proc`, or takes `&mut` | `func_calls_a_proc`, `func_takes_a_mut_borrow` | A func has no side effects. |
| A `match` that leaves a variant out, or names one twice | `enum_match_missing_a_variant`, `enum_match_same_variant_twice` | Every variant is named once. |
| Using a value that `match @value` consumed, or moving one that `match &value` borrows | `enum_value_used_after_match_consumed_it`, `enum_value_moved_inside_the_match_that_borrows_it` | The names in the arms hold its data. |
| An enum that has `Copy` or is frozen and holds a pointer | `enum_has_copy_with_a_pointer`, `enum_freeze_with_a_pointer` | A pointer is not pure data. |
| A type written without `@`, `&` or `#`, and a variable annotated `&T` | `types_bare_number_parameter_is_an_error`, `types_bare_let_annotation_is_an_error`, `types_a_let_annotation_is_owned_so_a_borrow_is_an_error` | Every type says how its value is held, and a variable owns its value (`E0417`, `E0365`). |
| Private field, private construction, private type | `structs_private_field`, `structs_private_construction`, `structs_private_type` | `pub` is how a file chooses what to show. |

Every kind of error has a code, `E0344` for a use after a move, and `gruv explain E0344` says what it means, with a program that gives it and the same program fixed. `gruv check file.gruv` prints every error of a program, one for each proc that has one, with its code and, for a moved value, the place it moved. The message text is what `gruv run` prints.

`gruv c file.gruv` prints the generated C of a program that has no errors, with a `// from file.gruv:LINES` line before each part. `--lines 3-9` gives the functions, structs and `raw` items that touch those lines, whole, and `--item name` gives the function or struct with that name. A program with errors prints them instead.

> **⚑ Flag 22 (open): the form of an error code.** A code is `E` and four digits, one per kind of error, never changed or reused: `E00xx` files, `E01xx` the lexer, `E02xx` the parser and `E03xx` the checker. Open: whether a code should be a short name instead, whether a message that changes keeps its code, and how a code that stops existing is marked.

`gruv signature file.gruv [name]` prints, as JSON, how each proc of the file takes its parameters (`@`, `@mut`, `&`, `&mut`) with their types, what it returns, whether it is `pub` or a `raw` function, and where it is, and for each struct its fields, whether each is `@mut`, whether it is `open`, and whether it `has Copy`, and for each enum its variants and the types of their data. With a `name`, or `module::name`, it gives the procs and structs of that name in any file. `gruv c file.gruv --json` prints the C with the line ranges of each part as data. A program with errors prints them instead, on stderr.

> **⚑ Flag 23 (open): what `gruv c` maps.** Each function, struct and `raw` item is a part with its Gruv lines and the lines of C it landed in. Not mapped: a function's prototype, the `#include` lines, the runtime, the `main` that starts the program, and single statements. Lines that touch nothing are an error (`E0010`), and a name that is not there is `E0009`. A struct or an enum comes out of `gruv.h`, where all the types are.

> **⚑ Flag 24 (open): what `gruv signature` says.** It reports what the checker knows about a declaration and nothing it would have to guess: the mode of each parameter, the types as written, `pub`, `raw`, the lines, and for a struct the fields (held `own`, or `mut` if declared `@mut`), `open` and `has Copy`. A proc whose first parameter is a struct of its own file is marked a method of it. A `name` matches a proc and a struct of that name alike. What a proc changes and whether it reaches `raw` are not reported yet. A parameter taken with `@` is the one that takes over the duty to free what it holds, so there is no extra field for ownership.

`gruv inspect file.gruv 12` (or `12:5`) prints, as JSON, what the compiler knows at line 12: the variables in scope at the statement that starts there, each with its type, how it is held (`own`, `own_mut`, `borrow`, `borrow_mut`), whether it can be reassigned or written to, where it is declared, whether it is moved before and after that statement (on every path, on some path or not) and where it was moved, and its last use. `--name x` gives the same for a variable called `x`, and for a proc, what it calls and what calls it, and for a struct its fields. A program with errors prints them instead.

> **⚑ Flag 25 (open): what `gruv inspect` says.** The state at a line is the state at the last statement that starts at or before it (and the column), so a line that continues a statement or closes a block gets that statement's. "Moved" is read from the same graph as the move errors, and a move on only some of the paths that reach a point is `some_path`. What a variable owes is said as `due` and `due_after` (no, on some path or on every path, with the line of its last use) and `disposal` (moved, freed or leaked), next to the older `owner` text. Pure data owes nothing, so its `due` is always no. A parameter is declared at its type. With errors, a line gets the errors at or before it.

> **⚑ Flag 26 (default taken): pure data is worked out from the fields, and a `c::` type counts as pure.** Numbers and `bool` are pure data, and so is a struct whose fields all are. A pointer (`*T`, `@*T`) in a field, however deep, makes a struct not pure and an owner (flag 45), and only pure data may have `Copy` (`E0370`) or be frozen. The `c::` types (`c::char`, `c::int32_t`) hold no pointer and no cleanup, so I counted them as pure, although the spec calls them "not numbers". Open: whether that is right, and how a generic type is pure (`Maybe<u32>` is, `Maybe<String>` is not). A struct still needs `has Copy` on every struct field that it holds, as before.

`gruv diff old.gruv new.gruv` says what a change did to the guarantees, one line per change: `file:line: kind item: detail`, or `no changes to the guarantees`. Both programs must pass `check`, otherwise it prints their errors and no diff. It reports a `raw` function or `raw { }` block that is new or gone (`raw_added`, `raw_removed`), more or fewer `.copy()` calls in a body and `has Copy` on a struct (`copy_added`, `copy_removed`), a `func` that became a `proc` and back (`func_became_proc`, `proc_became_func`), more or fewer `#x` freezes in a body and a parameter or field that gained or lost `#` (`freeze_added`, `freeze_removed`), more or fewer `.leak()` calls (`leak_added`, `leak_removed`), more or fewer `?` in a body (`try_added`, `try_removed`), a parameter that now moves or borrows differently, such as `&` to `&mut` (`param_changed`), a changed return type, parameter types or fields (`signature_changed`), procs, funcs and structs that are new or gone (`item_added`, `item_removed`) and `pub` or `open` changes (`visibility_changed`). Layout and comments are no change. `--json` prints what the `diff` tool of `gruv mcp` returns, with `old` and `new` as source or `old_path` and `new_path`. More or fewer `.leak()` calls in a body, including inside a `defer`, are `leak_added` and `leak_removed`.

> **⚑ Flag 34 (default taken): what `gruv diff` compares.** Items are matched by `module::name`, and the entry file of each program is one module whatever it is called, so `old.gruv` and `new.gruv` are compared by their items. Parameters are matched by position, an unnamed `raw { }` block by its text (and shown as `module::raw#N`, its place in the file), and `.copy()` and `#x` are counted per body, so moving one inside a body is no change. If a program has errors, the answer is its errors (the old program's if both) and no diff. The command exits with 0 whenever it could compare. Open: whether a changed `raw` function body should be a change, whether an argument can be a folder or an ore, and whether the old and the new program should be told apart when both have errors.

## 17. Not yet

Things the spec has and the compiler doesn't, roughly in the order I'd do them:

- **Strings, `List`, the heap, `io`**, shaped after Rust's `std`. See flag 15.
- **Borrows that live longer than a call** (`let view = &p`, returned borrows, borrowed fields) and the keys that make them safe. See flag 10 and `trust-spec.md`.
- **Anything on the heap in Gruv itself.** `Box`, `List` and `String` over the owners of flag 45. `free`, `leak`, the check on every path and `defer` are built.
- **`?` on a loop over `@`, on `is` and on an enum of your own, narrowed enums, and a catch-all arm.** `?`, handler blocks and `out` are built for `Maybe` and `Result` (flags 43 and 50 to 55).
- **Bounds (`<T has Clone>`) and abilities beyond `Copy`, closures.** Generic structs, enums and procs are built, see flags 35 to 40.
- **`for` loops, arrays and slices.**
- **Threads**, which freezing is for.

## Flags: the questions in one place

| # | Question | Status |
| --- | --- | --- |
| 1 | What comes first? | **Decided:** `raw` first, then a library shaped after Rust's `std`. |
| 2 | A literal with no context: fall back to `i32`/`f64`, or be an error? | Open. The compiler falls back. |
| 3 | Wrapping forms of `-` and `*`? A constant zero divisor as a compile error? | Open. Everything but `+%` panics. |
| 4 | Numbers: pass freely, or `@n` and `n.copy()`? | **Decided and built:** `@n` or `n.copy()`; operators read in place; `&i32` works. |
| 5 | Is a bare `u32` in a parameter or field allowed? | **Decided and built:** no, `@u32` (`E0417`). A type parameter and a pointer are the exceptions. |
| 6 | Uppercase struct names and parenthesized literals in `if`/`while` headers? | **Decided and built.** |
| 7 | Empty structs? | **Decided** the Rust way, not built. |
| 8 | `==` on structs? | **Decided** through an ability (`has Eq`), not built. |
| 9 | `let mut` and `mut` values: two permissions or one? | **Decided:** two, on purpose. |
| 10 | Borrows that live longer than a call. | **Decided** in direction: tags for where the data lives and for how long. Not built. |
| 11 | Values moved on some paths only, once they own memory. | **Default taken:** an error at the join (`E0400`). Open. |
| 12 | Moving a field out of a struct. | Open. Error: use `.copy()`. |
| 13 | `@mut` method receivers, a user `copy`, methods without an import. | Open. Error, built-in wins, error. |
| 14 | How much `mut` it takes to write a nested field. | Open. Every field on the way. |
| 15 | How the standard library gets built on `raw` procs. | Open. |
| 16 | `*c::void` can be copied, so a double free compiles. | **Decided and built:** `E0404`; see 45. |
| 17 | Raw code names Gruv structs in C. | **Decided:** short names for the file's own structs. |
| 18 | `func` for functions with no side effects. | **Decided and built:** the call rule and no `&mut`. |
| 19 | Tags in brackets, `[in -> out]` and `was`. | Proposal. See `trust-spec.md`. |
| 20 | `raw` without `proc`. | **Decided and built.** |
| 21 | Freezing with `#a`, for pure data only. | **Decided and built.** |
| 22 | The form of an error code, and what it keys on. | Open. `E` and four digits, one per kind of error, by phase. |
| 23 | What `gruv c` maps to the generated C. | Open. Whole items only, no statements, prototypes or runtime. |
| 24 | What `gruv signature` says and how it is asked. | Open. Plain data from the checked program; a `name` matches procs and structs; a field is `own` or `mut`, there is no borrowing field yet. |
| 25 | What `gruv inspect` says and how it is asked. | Open. The last statement that starts at or before the line; moved on every path or some path; `due` and `disposal` for owners. |
| 26 | Is a `c::` type pure data? | **Default taken:** yes, like a number. Open. |
| 27 | A variant with several values. | **Default taken:** `Rect(i32, i32)`, bound by position. Open. |
| 28 | A catch-all arm in `match`. | **Default taken:** none, every variant is named once. Open. |
| 29 | `match` and `if ... is` as expressions. | **Default taken:** statements only. Open. |
| 30 | What a `match` can look at. | **Default taken:** a variable or field with `&` or `@`, a borrow or a frozen value. Open. |
| 31 | Moving or writing what a `match` borrows. | **Default taken:** an error in the arms. Open. |
| 32 | The value after `if @x is ..`. | **Default taken:** moved on both branches; owned again in the `else` if it owes (48). Open. |
| 33 | Who can build an enum, and `==` on one. | **Default taken:** a `pub enum` is open, `==` is an error. Open. |
| 34 | What `gruv diff` compares and how it is asked. | **Default taken:** items by `module::name` with the entry file as one module, parameters by position, `raw` blocks by text, counts per body, errors and no diff if a program does not check. Open. |
| 35 | What a type argument can be. | **Default taken:** a plain type, `T` or `@T`. Open. |
| 36 | `has Copy` on a generic type. | **Default taken:** for every instance, each one checked. Open. |
| 37 | Bounds on type parameters. | **Default taken:** not built, `E0390`. |
| 38 | What a bare `T` means. | **Default taken:** owned, passed on by name. Open. |
| 39 | How far a generic can grow. | **Default taken:** 48 levels, 4096 instances, `E0391`; no generic `raw`. Open. |
| 40 | C names of instances. | **Default taken:** `gs_mod__Pair_Li32_bool_R`. Open. |
| 41 | Where `Maybe` and `Result` are written. | **Default taken:** Gruv source inside the compiler, module `gruv`. Open. |
| 42 | Methods of `Maybe` and `Result`. | **Default taken:** none, `match` instead. |
| 43 | `?`, handler blocks, `out`, `? (rest)`, narrowed enums. | **Built in part** for `Maybe` and `Result`: see 50 to 55. Open: `is`, loops, enums of your own, narrowed enums. |
| 44 | `Maybe::None` with nothing to give `T`. | **Default taken:** `E0387`. |
| 45 | Which values owe a free. | **Default taken:** every pointer, and what holds one; no non-owning raw pointer. Open. |
| 46 | What `free` and `leak` are. | **Default taken:** built-in methods; a user `free` wins for an explicit call; `leak` keeps the pointer reachable; `E0409`. Open. |
| 47 | Partial moves, overwriting owners, discarded owners. | **Default taken:** all errors (`E0348`, `E0402`, `E0403`). Open. |
| 48 | The `else` of `if @x is ..` over an owning enum. | **Default taken:** owns the value again. Open. |
| 49 | How `defer` is checked. | **Default taken:** replayed at every exit; `defer (&output)` knows a literal variant only. Open. |
| 50 | What `?` accepts and what the proc returns. | **Default taken:** `Maybe` and `Result`, the same kind and the same error type, no conversion. Open. |
| 51 | `?` as an exit. | **Default taken:** checked like a `return`, with the `defer`s; not in a deferred block. Open. |
| 52 | A `?` after a held owner in one expression. | **Default taken:** `E0412`. Open. |
| 53 | The handler block. | **Default taken:** `out value;`, must leave on every path, `(name)` owns the failure. Open. |
| 54 | `?` on a variable. | **Default taken:** `@r?`. Open. |
| 55 | `gruv diff` and `?`. | **Default taken:** `try_added`, `try_removed`. Open. |

Also open, and only in the spec and `HOLES.md` so far: what assigning through a `&mut` parameter means (`p = Point { .. }` in a proc that took `&mut Point`).
