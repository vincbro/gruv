# Trust specification (draft)

A proposal for checking program logic at compile time, the way ownership checks memory. It is not part of `language-spec.md` yet, and all syntax here is tentative.

## Motivation

Ownership and borrowing catch memory bugs. They say nothing about logic: that an index is inside a list, or that a game lobby never holds more than 64 players. Those rules live in comments, tests and the programmer's head, and a missed check is a bug.

**Trust lets a program state its rules, and makes the compiler reject code that could break them.**

This matters more as AI writes more code. Code that doesn't uphold the rules doesn't compile, and a reviewer can look at what changed in the rules instead of rereading the code.

## Ensures are opt-in

**You can write Gruv without writing a single `ensure`.** You only have to satisfy the ensures of the code you use, including the standard library, and an `if` or an `assert` is enough for that. It is not the recommended style, but it is fully supported.

```c
// List indexing requires i < xs.len(). This function has no ensures of its own.
proc print_at(xs: &List<String>, i: @usize) {
    if i < xs.len() {
        xs[i].print();
    }
}
```

Ensures can be added later, where they are worth it.

### The default is the proven version

In Rust, access without a bounds check is `get_unchecked`, and it is unsafe. In Gruv it is safe, because the bound is proven, so the naming is flipped: **the short name requires the proof and has no runtime check, and `_checked` checks at runtime and returns a `Maybe`.** The standard library follows this pattern.

```c
func get<T>(xs: &List<T>, i: @usize[< xs.len()]) &T
func get_checked<T>(xs: &List<T>, i: @usize) @Maybe<&T>

if i < xs.len() {
    xs.get(i.copy()).print();           // proven, no check
}

let x = xs.get_checked(i.copy())? {     // not proven, checked
    return;
};
```

## Funcs and procs

A function is either a `func` or a `proc`. The split is what makes ensures simple, because a `func` has no effects to track.

A **`func`** is pure: its result depends only on its arguments.

- It may call only other funcs, and `raw` functions (see below).
- It takes `@`, `@mut` and `&` parameters. It takes no `&mut`.
- It cannot allocate, and it reads no mutable global state.
- Changing an owned value it was given counts as pure: the same input gives the same output, and the caller can no longer see the old one. The compiler can do the change in place.

A **`proc`** may call anything, including IO and allocation. It is the only kind that can reach an allocator, so **procs allocate and funcs compute.** A func that needs room is given it, and says so in its type:

```c
// It cannot allocate, so it asks for room and hands the string back.
func push_char(s: @mut String[.len() < .cap()], c: @char) @String[.len() == was(s.len()) + 1 && .cap() == was(s.cap())]
```

**Tags may call funcs, and only funcs.** This is why `.len()` and `.cap()` can appear in them. A contract talks about the real code, not a second language written for proofs, and since tags compile to nothing, a func in a tag costs nothing at runtime.

**A func can be turned into a proc but not the other way.** Changing a pub `func` to a `proc` breaks its callers, since they may be funcs. Changing a `proc` to a `func` does not.

**`raw` is trusted, the way `unsafe` is in Rust.** A named raw (`raw name(params) Ret { C }`) is called like any function, from a func or a proc, and nothing checks that its C body is pure. If something breaks, it is the first place to look. So "a func is pure" really means "pure, except for what its raws do". Raws are counted (see *Tooling*), and the toolchain can list every func that reaches one.

## Tags

A **tag** is something known about a value, such as `<= 64`. There are two kinds.

- A **hard tag** is written in brackets after a type. The clause is called an **ensure**. It is part of the type and must always hold.
- A **soft tag** is learned from the code: an `if`, an `assert` or an assignment. It is never written in a type, and it is dropped when the value might change.

**Hard tags come from the type. Soft tags come from the flow.** Some hard tags are built in, such as an unsigned integer being `>= 0`.

The sigils in front of a type (`@`, `&`, `&mut`, `#`) say how a value is held. The brackets after it say what is known about it: `@mut String[.cap() >= 512]`.

The full vocabulary:

| Written | Meaning | Debug | Release | If it is false |
| --- | --- | --- | --- | --- |
| `assert(P)` | check it now | checked | checked | panic |
| `T[P]` | it is proven | free | free | cannot be false, unless unchecked code in `raw` broke it |

## Where tags go

A tag can be placed on any type. It means the same thing everywhere; what differs is who proves it and how long it lives.

```c
// Field: holds for as long as the lobby exists.
struct Lobby {
    players: @mut u8[<= 64],
}

// Parameter: the caller proves it, the body assumes it. Holds for the call.
func get(xs: &List<u8>, i: @usize[< xs.len()]) @u8

// Return type: the body proves it, the caller assumes it.
proc roll() @u8[>= 1 && <= 6]

// Mutable borrow: every write inside must satisfy it.
proc damage(hp: &mut u8[<= 100])

// Struct: a rule over several fields.
struct Range[start <= end] {
    start: @mut u32,
    end: @mut u32,
}
```

A precondition is a tag on a parameter, and a postcondition on a result is a tag on the return type. A tag is part of a function's signature, so adding one can break callers.

### Entry and exit: `[in -> out]`

A tag with one part, `[P]`, holds for as long as the value is live. On a parameter, that is from the call to the return.

A tag with two parts, `[P -> Q]`, reads as "P becomes Q". **P must hold when the function is called, and Q holds when it returns.** Nothing is promised in between. `[-> Q]` has no precondition.

`was(x)` is the value `x` had when the function was called. It is written in the exit part, and in a return type.

```c
proc push<T>(xs: &mut List<T>[.len() < .cap() -> .len() == was(.len()) + 1], x: @T)
proc reset(n: &mut u8[-> == 255])
proc clamp(n: &mut u8[<= 100])                 // no arrow: holds the whole time
```

- A return type and a field have no entry, so they take one part.
- An owned parameter is moved in, so it has no exit. What happens to it is said on the return type, which can name the parameter: `@String[.len() == was(s.len()) + 1]`.
- Inside a bracket, a leading `.` is the value the bracket is on, and other names are other parameters.

## The rules

### 1. An ensure lives as long as what carries it

A field's ensure holds for the life of the struct. A parameter's ensure holds for the duration of the call.

When an ensure mentions **another value**, `&` decides whether the two stay tied together:

- Without `&`, the other value is read at the point the ensure is proven. For a return type, that is when the function returns.
- With `&`, the ensure is linked to the other value and must hold for as long as both live.

```c
func find(xs: &List<u8>) @usize[< xs.len()]     // less than len, when it returned
func find(xs: &List<u8>) @usize[< &xs.len()]    // less than len, always
```

With the first one, and a list of length 5:

```c
let i = find(&xs);      // i < 5
xs.push(@9);            // len is 6, so xs[i] is still ok
xs.clear();             // allowed. len is 0, so xs[i] is now an error
```

`i < 5` never becomes false, it just stops being enough to index with. With the linked version, `xs.clear()` itself is the error for as long as `i` lives.

The fields in a struct's own ensure, such as `[start <= end]`, are always linked.

### 2. Soft tags are learned and dropped

A soft tag is valid until something it mentions might change. A tag on a value that cannot change, such as a frozen `#` value, lasts for the rest of its scope.

```c
assert(xs.len() > 1);
get(&xs, 1);        // ok
xs.clear();         // the tag on xs.len() is dropped
get(&xs, 1);        // error
```

### 3. Using a value as `T[P]` requires its tags to imply `P`

Hard and soft tags both count.

```c
let mut n: @u8 = read_input();
if n <= 10 {
    lobby.players = n.copy();   // ok: <= 10 is inside <= 64
    n = read_input();           // the tag is dropped
    lobby.players = n.copy();   // error
}
```

A mutable borrow has a second requirement, which depends on its form. With `[P]`, every write the function may make must keep `P` true. With `[P -> Q]`, only `Q` is checked at the return, and it must imply the tags of the place that was passed in. This is checked against the function's effects, together with what the caller knows.

```c
reset(&mut lobby.players);      // error: 255 is not <= 64
clamp(&mut lobby.players);      // error: clamp may write 90
```

The parameter doesn't need to repeat the original ensure. `push` knows nothing about lobbies or 64. It says what it does, and the caller does the math:

```c
// players: @mut List<@Player>[.len() <= 64]
if lobby.players.len() <= 63 {
    lobby.players.push(@bo);    // ok: <= 63, plus 1, is <= 64
}
lobby.players.push(@cy);        // error: len might be 64
```

A read-only borrow can be passed with weaker ensures, or none.

### 4. A write must keep every live ensure true

This covers every ensure that might see the write, including ones on other borrows of the same data.

```c
proc f(a: &u8[<= 64], b: &mut u8) {
    b = 10;     // ok: fine even if b is a
    b = 255;    // error: b might be a
}
```

## The solver

The solver is deliberately simple. It answers one question: **do the tags on this value imply the required tags?** There is no SMT solver, because which programs compile is part of the language and must be predictable.

- Ranges against constants are compared by inclusion: `<= 10` implies `<= 64`.
- Operators move ranges: a value that is `<= 63` is `<= 64` after `+= 1`.
- Branches narrow: after `if n == 64 { return; }`, a value that was `<= 64` is `<= 63`.
- A func in a tag, such as `.len()`, is an opaque name. Two calls of the same func with the same arguments are equal, because a func is pure, and the solver knows nothing else about them beyond the written rules.
- Tags between two values, such as `i < xs.len()`, match exactly or through a short list of written rules. The list is still to be defined.

**"I don't know" is an error.** If the tags don't imply the ensure, the code does not compile.

## Keys

Gruv allows several mutable borrows of the same value, so "might this change?" cannot be answered by looking at the variable name.

**Every borrow carries a key: the identity of the data it points to.** A key is a path, such as `player.name`. Keys exist only at compile time.

- Two keys might be the same, or overlap, unless something proves they don't.
- A write to a field drops tags about that field and about what contains it, but not about its siblings.
- A borrow can have one of several keys: `if flip { &mut xs } else { &mut ys }` has the key `xs | ys`, and a write through it affects both.
- A key can depend on a value: `&mut lists[i]` and `&mut lists[j]` are the same if `i == j`.

### `is` and `in`

- `a is b`: `a` and `b` have the same key. This implies `a == b` (floats excepted, since `NaN != NaN`), but `a == b` does not imply `a is b`.
- `a in b`: `a is b`, or `a` is somewhere inside `b`. `&player.name in &player` is true.

Both can be used in a tag, so exclusivity is not a separate feature. Two borrows don't overlap when neither is in the other:

```c
proc second(
    a: &List<u8>[.len() > 1],
    b: &mut List<u8>[!(a in b) && !(b in a)],
) @u8 {
    b.clear();
    return a[1];    // ok: clearing b cannot touch a
}

second(&xs, &mut ys);   // ok
second(&xs, &mut xs);   // error
```

Both directions are needed. With only `!(b in a)`, a caller could pass `&player.name` and `&mut player`, and a write to `b` would change `a`.

Aliasing is allowed until a function needs it not to be, and only that function's callers pay.

## Borrowing and ownership

**The original value holds the tags. A borrow is a tag saying which value it points at.** Lifetimes follow from keys, so there is no lifetime syntax.

### Returned borrows

A tag on a returned borrow says what it points into. It can depend on the arguments.

```c
func name(p: &Player) &String[in p]

func pick(first: @bool, a: &String, b: &String) &String[if first { is a } else { is b }]

let s = pick(true, &x, &y);
@y.free();      // ok: first was true, so s is x
s.print();
```

If it were only known that `s` is `x` or `y`, freeing `y` would be an error.

### Stored borrows

Storing a borrow binds the place it is stored in. The value pointed at cannot be freed or moved while that binding is live.

```c
attach(&mut h, &text);      // now: h.label is text
@text.free();               // error: h.label points at text

h.label = &other;           // now: h.label is other
@text.free();               // ok
```

Whether a borrowed field can be pointed at something else is a permission, so it is written with `mut`. What it currently points at is a tag, so it is inferred. `mut &T` can be repointed, while `&mut T` can change the value it points at.

```c
struct Banner {
    title: &String,
    label: mut &String,
}

let banner = mut Banner { title: &name, label: &waiting };

banner.label = &starting;   // ok: banner.label is now starting
@waiting.free();            // ok: nothing points at it anymore
banner.title = &other;      // error: title is not mut
```

As with any field, repointing needs both `mut` on the field and write access to the struct.

### Invalidation

**A borrow requires that what its key names still exists.** A change kills a borrow only if it can't be proven that this is still true afterwards. Borrows of the value itself stay valid.

```c
let lvl = &player.stats.level;
player.stats.level += 1;        // ok: level still exists
lvl.print();

let first = &player.names[0];   // requires player.names.len() > 0
player.names.push(@name);       // ok: len only grew
first.print();

player.names.clear();           // len is 0
first.print();                  // error: names[0] no longer exists
```

A slice works the same way: `&name[0..3]` requires `name.len() >= 3`. `name.push('!')` keeps it, `name.clear()` kills it, and `name.pop()` keeps it if `name.len()` is known to be at least 4 before the pop.

Changing an enum variant kills borrows into the old variant. This gives a precise meaning to the "invalidating changes" in `language-spec.md`.

Growing a buffer may move it in memory, so a borrow into one cannot compile to a raw pointer to its contents. It has to reach them through the owner, by index or range.

## Signatures and inference

A caller does not look inside a body, so a function's signature carries what the function does: what it writes, what it binds and what its result points into. For a `&mut` parameter, that is the exit part of its tags.

**Effects and promises are inferred unless they are written.** This includes `pub` functions. A `func` has none to infer: it writes nothing outside its own owned values.

```c
// Inferred: h.label is s afterwards.
proc attach(h: &mut Holder, s: &String) {
    h.label = s;
}

// Written: the same, and the body is checked against it.
proc attach(h: &mut Holder[-> .label is s], s: &String) {
    h.label = s;
}
```

If an effect is inferred and the body changes, a resulting error appears at the callers. If it is written, the error appears in the function. A lint can suggest writing them on `pub` functions.

**Requirements on the caller are never inferred.** A body that needs something it cannot prove is an error in that body.

```c
func get(xs: &List<u8>, i: @usize) @u8 {
    return xs[i];   // error: i might be out of bounds
}
```

The programmer chooses between handling it, asserting it and writing `[< xs.len()]` on `i`.

Where there is no body to infer from, effects must be written: functions in an `ability`, function pointers and `raw` functions.

## Unsafe blocks

Some changes cannot be made one write at a time. No order of single writes keeps `a + b == 100` true while changing `a` and `b`. An `unsafe` block allows writes that break an ensure, and proves the ensure again at the end.

```c
unsafe {
    r.start = 10;
    size(&r);       // error: r's tags are not valid here
    r.end = 20;
}                   // start <= end is proven, the tags are valid again
size(&r);           // ok
```

1. Inside the block, a write does not have to keep ensures true.
2. A value that has been written to has no valid tags until the end of the block, and neither does anything that might overlap it. Values that haven't been touched keep theirs.
3. Anything that needs an invalid tag is an error. This includes calls and operators: `r.end - r.start` is an error above if it relies on `start <= end`.
4. Leaving the block proves every ensure again. `return`, `?` and `break` cannot leave it, since they would skip the proof.

This is the same idea as the rule for moved fields in `language-spec.md`: a value may be temporarily invalid as long as nothing can observe it.

`unsafe` does not permit unchecked work. That is still `raw`.

There is no way to assume something without proving or checking it. When the compiler can't prove what you know, use `assert`.

## Compiling to C23

- `assert(P)` compiles to a check.
- Tags in brackets and `unsafe` compile to nothing.
- A `func` compiles to a C function like any other. A change to an owned value it was given is done in place.

A false ensure leads back to unchecked work: code in `raw`. These can be found, counted and reviewed.

## Editor support

The language server shows a value's tags on hover: what is known, where it came from and what was lost. It also shows a function's inferred effects, and labels the two parts of `[in -> out]` as `entry` and `exit`.

```text
n: @mut u8

ensure  <= 64          declared at lobby.gruv:4
known   <= 10          from `if n <= 10` at line 12
known   != 0           from `assert(n != 0)` at line 14
```

```text
n: @mut u8

ensure  <= 64          declared at lobby.gruv:4
dropped <= 10, != 0    `read(&mut n)` at line 17 may have written n
```

A compile error about a missing tag prints the same information. The compiler therefore keeps the origin of every tag, including dropped ones.

## Tooling

These are ideas that the same annotations make possible.

- **Fuzzing.** Generate inputs that satisfy a function's ensures, run it and see whether any of its `assert`s fail. This cannot prove that they hold, but it can find inputs where they don't. The fuzzer should report how many inputs satisfied the ensures, and keep counterexamples to replay.
- **A CI ratchet.** Count `raw` functions, possible panics and runtime asserts separately. A commit may not raise a count without a human approving it and giving a reason.
- **A raw reach report.** List every `func` that can reach a `raw`, directly or through other functions, since that is where "pure" is a promise and not a check.
- **An ensure diff.** Show which asserts and `raw` functions a change added, and which ensures it changed or removed. Note the direction: a parameter that demands less from its callers has improved.

## Open questions

- [x] **Overflow:** `+` panics unless the tags prove it fits, and `+%` wraps.
- [x] **Mutable borrows of ensured values:** checked against the function's effects (rule 3).
- [x] **Relational ensures on return types:** read at return unless linked with `&` (rule 1).
- [x] **Rebindable borrow fields:** written `mut &T`. To be added to `language-spec.md` when this proposal is merged.
- [x] **Pure and impure functions:** `func` and `proc`. Funcs take no `&mut`, cannot allocate, and are the only functions a tag may call. `raw` is trusted and callable from both.
- [x] **Writing the state after a call:** `[in -> out]` and `was(x)` replace `after` and `old`.
- [ ] **A needs-freeing tag:** `language-spec.md` uses a tag for whether a value needs freeing. How it is learned and dropped is not written down here yet.
- [ ] **An empty exit part:** what `[P ->]` means. Either nothing is promised about the exit, or it is inferred from the body like an unwritten effect. `[P]` alone is not it: that holds the whole time.
- [ ] **One bracket for two kinds of tag:** facts about a value (`.len() > 1`) and where a borrow points (`in p`, `is a`) share the brackets. `&String[in p]` can be misread as "the string is in p".
- [ ] **Branches in effects:** how to write effects that depend on a branch, or that only say a range or that something is unchanged.
- [ ] **Effects on private fields:** a tag may call pub funcs such as `.len()`, which covers `push`. It is open whether anything still needs a coarse effect like "writes contents".
- [ ] **`&mut` in a func:** it is left out for now, since owned-in and owned-out gives the same power, and several `&mut` borrows of the same data are allowed. Is that final?
- [ ] **Termination:** a func in a tag has to finish, or the tag means nothing. Either every func must be shown to terminate, or only some can appear in tags. This depends on how loops and recursion are checked.
- [ ] **Panics:** the direction is that a panic is not an effect, since it does not break "same input, same result". A separate "never panics" promise may be wanted later.
- [ ] **Abilities and closures:** which kind each ability method is, and whether a func can take a proc as an argument. A `func` can be used where a `proc` is expected, but not the other way. Effect polymorphism is the heavy fix and is not planned.
- [ ] **Relational rules:** the written list of rules for tags between two values, such as `.len() + n <= .cap()`. Wuffs names its rules and cites them in a proof, which may be worth copying.
- [ ] **Loops and branches:** what is known after an `if` where only one branch writes, and how does a tag survive a loop?
- [ ] **Locals and inference:** can a `let` declare an ensure, and does `let n = roll()` keep the return type's ensure as a hard tag or a soft one?
- [ ] **Borrows into buffers:** how a borrow reaches its contents through the owner when it is stored or nested (a slice of a string in a list of lists), and what that costs. Also whether `insert(0, x)`, which moves what is at index 0, keeps a borrow of index 0.
- [ ] **Keys in generics and closures:** how are keys tracked for borrows held in a type parameter or captured by a closure?
- [ ] **Runtime key checks:** can `is` and `in` be asserted at runtime? Comparing addresses is not enough on its own, since a struct and its first field can share an address.
- [ ] **Struct-level rules:** `struct Range[start <= end]` puts the rule next to the name. It could instead go after the closing brace.
- [ ] **Type aliases:** a refined type is a type, so `type Dice = u8[>= 1 && <= 6]` would name it. The language has no `type` alias yet.
- [ ] **Syntax:** how a bracket refers to its own value (`.len()`, or a bare `<= 64` for a number), and whether non-overlap deserves a shorthand. If arrays are ever written `[T; N]`, they look like a split bracket, though one comes before the type and one after.
- [ ] **The word `ensure`:** brackets remove it from the syntax. It stays as the name for the concept, but it can no longer be searched for in code, so the toolchain has to answer "which ensures changed".
- [ ] **`raw` and C:** which tags survive a `raw` function?
- [ ] **Name clash:** `language-spec.md` already uses "trust" informally ("Trust with visible limits", "The signature is trusted"). Those may need rewording.

## Related work

- [Wuffs](https://github.com/google/wuffs): refinement types such as `base.u32[..= 100]`, facts learned from `if`s, and a checker that proves bounds without an SMT solver. Closest to tags.
- [Verus](https://verus-lang.github.io/verus/guide/toc.html): `spec fn` (pure, total, ghost), `proof fn` and `exec fn`, with `requires` and `ensures`. A pure function can appear in a contract, but it has to be written twice, once for the proof and once for the code.
- [Verse](https://verselang.github.io/book/13_effects): a lattice of effects (`computes`, `reads`, `transacts`). Adding an effect to a published function breaks callers, and removing one does not.
- [Rattle](https://github.com/anthropics/rattle): a Rust-like language with `requires` and `ensures` proved in a separate proof language. Purity is an attribute (`#[total]`), and its README lists a unified effect system as an open question. It is a research preview.
- [Flux](https://github.com/flux-rs/flux): refinement types for Rust.
- [Prusti](https://github.com/viperproject/prusti-dev) and [Creusot](https://github.com/creusot-rs/creusot): pre- and postconditions for Rust.
- SPARK (Ada) and Dafny: languages built around proving contracts.
- *Alias Types* (Smith, Walker and Morrisett) and separation logic: reasoning about whether two references may overlap, which is what keys do.
