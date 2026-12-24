# TODO

Everything needed to take Gruv from a draft to a language people can use. Phases are in the order we should do them. **Decide** means we have to talk it through first, the rest is work.

The specs stay the source of truth. When a decision is made, it goes into the spec and gets ticked off here.

The current build run takes another order, in [`GOAL.md`](GOAL.md): enums, generics and ownership come first, then the keys of Phase 2, so that borrows have heap data to protect. Keys still come before the standard library, and tags are left for later.

## Phase 0: Finish the design enough to start

### Basics the spec doesn't define yet

- [x] Decide: integer, float and boolean types, with no implicit conversions
- [ ] Decide: `char`
- [x] Decide: overflow of `+` (panic unless proven, `+%` wraps)
- [ ] Decide: overflow of the other operators
- [ ] Decide: division by zero and out-of-range shifts
- [ ] Decide: conversions between number types
- [ ] Decide: the type of a literal, and what `let i = 0` infers
- [ ] Decide: fixed-size arrays and slices
- [x] Decide: `String` vs a borrowed view (one type: `@String` owns, `&String` is a pointer and a length)
- [ ] Decide: string encoding, indexing by bytes or characters, char literals, formatting
- [ ] Decide: indexing, including how to move a value out of a list
- [x] Decide: loops (Zig-style `for`, `while` with a continue expression, labeled breaks)
- [x] Decide: the syntax for a loop label (as in Zig)
- [x] Decide: how a type becomes something `for` can loop over (the `Iter` ability)
- [ ] Decide: what the `Iter` ability requires
- [x] Decide: leaving a `for` over `@` early (`? (rest)` receives what is left after a `break`)
- [ ] Later: `return` and `?` out of a `for` over `@` when what is left needs freeing
- [x] Decide: struct literal syntax (`Name { field: value }`, uppercase names, parentheses in `if` and `while` headers)
- [x] Decide: one `mut` or two: two. `let mut p` lets `p` take a new value, `let p = mut Point {}` lets `p.x` change
- [x] Decide: passing a number variable: it is moved with `@n` or copied with `n.copy()`, like everything else, and operators read in place
- [x] Decide: `==` on a struct goes through an ability, as with Rust's traits (`has Eq`)
- [ ] `has Eq` and the other generated abilities: which exist and what they need
- [ ] Empty structs, the Rust way, with a hidden byte in C (rejected until then)
- [ ] Borrows that live longer than a call, with tags for where the data lives and how long (see Phase 2)
- [ ] `&mut` of a number, which needs a way to write through a borrow
- [x] Decide: evaluation order of arguments and operands (left to right, always; the V0 compiler uses temporaries)
- [ ] Decide: what `==` does on enums (the V0 compiler rejects it)
- [ ] Decide: constants and globals
- [ ] Decide: the signature of `main`, program arguments and exit codes
- [ ] Decide: what a panic prints and does
- [ ] Decide: `import` rules (paths into folders, whether cycles stay allowed, re-exports)

### Borrowing and ownership

- [ ] Decide: borrows that point at each other (`a.next = b; b.next = a`)
- [ ] Decide: graphs, trees with parent links and doubly linked lists
- [ ] Decide: borrowing two elements of one list, `xs[i]` and `xs[j]`
- [ ] Decide: mutating a list while iterating over it
- [ ] Decide: what `swap` does to keys, borrows and ensures, since it copies bytes
- [ ] Decide: what `leak` does to borrows and ensures
- [ ] Decide: keys for borrows inside `Maybe`, `Result` and other enums
- [ ] Decide: keys for borrows in generics (`List<&String>`)
- [ ] Decide: `&mut` as a type argument
- [ ] Decide: closure captures and their parameter modes
- [ ] Decide: how `defer` interacts with stored borrows and tags

### Ensures and tags

- [ ] Decide: loops (forget by default, `while ... ensure(...)` to keep more)
- [ ] Decide: what is known after branches merge
- [ ] Decide: the written list of rules for tags between two values
- [ ] Decide: whether a `let` can declare an ensure
- [ ] Decide: whether `let n = roll()` gets a hard or a soft tag
- [ ] Decide: effects with branches ("adds one if it returned true")
- [ ] Decide: effects that give a range, or say something is unchanged
- [ ] Decide: effects on private fields seen from another file
- [ ] Decide: effects of recursive functions
- [ ] Decide: ensures on enums and on variant data
- [ ] Decide: ensures in generic code and on type arguments
- [ ] Decide: ensures in abilities, and whether an implementation may demand less or promise more
- [ ] Decide: what an expression inside `ensure` may contain (calls? which operators?)
- [ ] Decide: how an ensure names its own value (`<= 64`, `.len > 1`)
- [ ] Decide: a shorthand for "these two don't overlap"
- [ ] Decide: whether `is` and `in` can be asserted at runtime
- [ ] Decide: `is` for keys next to `is` for patterns, and `in` next to a future `for ... in`
- [ ] Decide: nested `unsafe` blocks, and ensures that are broken when a panic happens
- [ ] Decide: which tags survive `raw` blocks

## Phase 1: Smallest possible compiler

- [x] Choose the language the compiler is written in (Rust)
- [ ] Choose the C compilers and platforms we support for C23
- [x] Lexer with source positions
- [x] Parser for procs, `let`, `if`, `while`, calls
- [x] Structs of pure data: declarations, literals, fields, `open`, `has Copy`, `@`, `&` and `&mut` parameters, moves, methods
- [ ] Structs with owned heap fields, and `let` with a borrow (needs keys, see Phase 2)
- [x] Name resolution and basic type checking
- [x] C23 emitter, with a `.c` and `.h` per file and a runtime in `gruv.h` and `gruv.c`
- [x] Basic `import` and `pub` for files in the same folder
- [x] `gruv build` and `gruv run` for a single file
- [x] Test runner: programs that must compile, programs that must fail with a given error
- [x] Memory checks on every test program and book example: ASan, UBSan and leaks (`just check-memory`, macOS)
- [ ] Hello world runs
- [ ] CI

## Phase 2: Prototype keys and tags

The riskiest part, so it comes before everything it could invalidate. No generics, no enums, no nice errors.

- [ ] Write 30+ test programs first: use after free, double free, iterator invalidation, aliased writes, cycles, and valid programs that must not be rejected
- [ ] Keys for locals and fields
- [ ] Invalidation: a change kills a borrow only if what it points at might no longer exist (`push` keeps, `clear` kills)
- [ ] Returned borrows
- [ ] Stored borrows and `mut &T` fields
- [ ] Inferred effects, `[in -> out]` and `was`
- [ ] Soft tags and `if` narrowing
- [ ] Range ensures
- [ ] Snapshot and linked (`&`) relational ensures
- [ ] `unsafe` blocks
- [ ] Measure: what is wrongly accepted, what is wrongly rejected, how slow it is
- [ ] Decide: keep, adjust or redesign, and update `trust-spec.md`

## Phase 3: Write the real spec

- [ ] Merge `trust-spec.md` into `language-spec.md`
- [ ] Add `mut &T` fields to the language spec
- [ ] Replace "invalidating changes" and the safeguard with the key rules
- [ ] Reword the informal uses of "trust"
- [ ] Number every rule, each with a program that compiles and one that doesn't
- [ ] Write down the grammar
- [ ] Turn every spec example into a compiler test
- [ ] Update the guide and README

## Phase 4: The full language

- [ ] Modules, `pub`, private fields, `open struct`
- [x] Ownership: moves, `free`, `leak`, the free-or-move check on every path (every pointer is an owner, see flag 45 of `book.md`)
- [x] Generated cleanup (`gruv_free_*`, `gruv_leak_*`)
- [ ] Custom cleanup: the generated cleanup does not call a user `free` (`E0409`)
- [ ] `@*T` and `*T`: built as one owning type. A non-owning raw pointer is open
- [x] `func` and `proc`: the func rules (no `&mut`, no allocation, only funcs and raws), `func` usable where a `proc` is expected. The V0 compiler checks the call and `&mut` rules; allocation waits for the heap
- [x] Pure data, worked out from the fields, and freezing: `#a` on an owned value of pure data
- [ ] Fixed-size arrays
- [ ] Methods
- [ ] Abilities, `has`, generated `Copy` and `Clone`
- [x] Generics with monomorphization: structs, enums and procs, with the arguments worked out. The V0 compiler has no bounds, no borrowed type arguments and no `has Copy` for one instance
- [x] Enums, `match`, `if ... is`: variants with data, exhaustive `match` on `&` and `@`, the C layout and pure data. The V0 compiler has no catch-all arm, `&mut` match or `rest` yet
- [x] `Maybe` and `Result` as generic enums from a prelude. No methods yet
- [x] `?`, handler blocks, `out` and `? (name)` for `Maybe` and `Result`: the same kind and error type, an exit like `return` with the `defer`s, and `E0412` for a held owner (flags 50 to 55)
- [ ] `? (rest)` after `is` and after a loop, narrowed enums, `?` on an enum of your own and on a borrow
- [x] `defer` and `defer (&output)` (replayed at every exit, `?` included)
- [ ] Closures
- [ ] `for` loops, including the error for leaving a loop over `@` early
- [ ] `assert`
- [ ] Debug and release builds

## Phase 5: C interop

- [ ] Decide: how Gruv types map to C types
- [ ] Decide: how `raw` turns raw data into safe values
- [ ] Decide: underscore rules for the `c` namespace
- [ ] Decide: nullable pointers and ownership across the boundary
- [x] `raw { C text }` at the top of a file, copied into the C file as it is
- [x] A named `raw` with a C body, called like any function from a `func` or a `proc`
- [x] `*c::void` and `*c::char` and the like: opaque raw pointers that are held, passed and returned
- [x] The `c::` types, under C's names: `c::char`, `c::int32_t`, `c::size_t`, and so on. `c::int` and `c::long` are errors
- [x] String literals as `&c::char`, for a parameter or a `let`
- [x] `#line` directives, so C errors in raw text point at the `.gruv` file
- [x] Short names for the file's structs in raw text
- [ ] Wrap the standard library one function at a time in raw functions: `malloc`, `free`, `realloc`, `memcpy`, `write`
- [x] `*c::void` is not `Copy`, so that a double free does not compile
- [ ] A `Box` over it, written in Gruv
- [ ] Then the heap, `String`, `List` and the rest in plain Gruv, with the API of Rust's `std`
- [ ] Abilities with type arguments and bodies, `i32 has Eq<i32> { .. }`, then operators that call them
- [ ] Write the numbers in Gruv on top of the `c::` types, with `Copy`, `Eq`, `Add` and `Into` by hand
- [ ] Pointers to Gruv types, `*T`
- [ ] `str` and `String`, wrappers around `*c::char` with a length (`str` can wrap a `&c::char` once borrows can live in a field)
- [ ] The language server hands raw text to clangd, with `#line` mapping
- [ ] Decide: calling C functions without a raw function per call (types of C functions)
- [ ] A `raw` text whose C has a macro with an unmatched brace
- [ ] A conversion between Gruv numbers that can fail (`try_into`, wrapping, saturating), which needs `Maybe`/`Result`
- [ ] Written effects on C declarations

## Phase 6: Standard library

Decided: the API of `String`, `List`, maps and the rest takes its shape from Rust's `std`, where the ownership model allows it. We don't package a libc. `std/` is written in Gruv on top of a small runtime in C, which uses standard C wherever it can, so there is as little per-platform code as possible. macOS and Linux for now, Windows later.

- [ ] Decide: allocator function name, how it reports failure and how origin is kept
- [ ] `alloc` and the `Allocator` ability
- [ ] Arenas
- [ ] `List`, with effects on every method
- [ ] Naming convention: `get` requires a proof, `get_checked` checks at runtime and returns a `Maybe`
- [ ] `String`
- [ ] Hash map and set
- [ ] `io` and formatted printing
- [ ] Files and paths
- [ ] Math
- [ ] Time and random
- [ ] Processes and environment

## Phase 7: Threads

- [ ] Decide: the handle, joining and channel types
- [ ] Decide: how ensures and tags work on data shared between threads
- [ ] `std::thread::spawn`
- [ ] Channels
- [ ] Locks and atomics
- [ ] `Shared<T>`: handles, mutability, cycles, weak handles, atomic counts

## Phase 8: Developer experience

The tools for coding agents are described in `toolchain-spec.md`, and the current run builds them early (`GOAL.md`).

- [ ] Errors as data: a code, and a source location for each link in the chain
- [x] A source map from Gruv lines to the generated C (functions, structs and `raw` items; `gruv c FILE [--lines A-B | --item NAME]`)
- [x] `gruv mcp` with `learn`, `search`, `check` and `explain`, each also a command, and a wrong and a right program for every code a program can give
- [x] `gruv mcp`: `signature` and `c`, each also a command (`gruv signature FILE [NAME]`, `gruv c --json`)
- [x] `gruv mcp`: `inspect` (`gruv inspect FILE LINE[:COL]` or `--name X`): type, how held, moved on every path or some path, last use; what a borrow points at and what is due wait for the checker
- [x] Fixes from a fresh agent's first programs: a hint on `shapes.item` (`E0307`), `run` and `build` print each error once with its code, `gruv check` says `ok`, and the primer teaches `::`, the number patterns and the mistakes to expect
- [x] `gruv diff OLD NEW` and the `diff` tool: new or removed `raw`, `.copy()` counts and `has Copy`, `func` and `proc` swaps, freezes, `.leak()` counts, parameters that move or borrow differently, signatures, items and `pub`
- [ ] `gruv diff`: what a proc now reaches through `raw`, and the diff of a folder or an ore
- [ ] Later: typed holes, `???`, answered with the type needed and the values available
- [ ] Error messages that show where a tag came from and what dropped it
- [x] Language server (lamp), `gruv lsp`: diagnostics, hover and go to definition; setup for wend in `editors/lsp.md`
- [ ] Language server: completion, hover from the checker's types (so also fields and methods), hover that shows where a value moved
- [ ] Hover: tags, dropped tags and inferred effects
- [ ] Show where a value was moved
- [ ] Formatter (polish), `gruv fmt`
- [ ] Linter (assay), `gruv lint`, including suggesting written effects on `pub` functions
- [ ] Editor extensions and syntax highlighting (the tree-sitter grammar is in `editors/tree-sitter-gruv/`, set up for wend)
- [ ] Debugging: `#line` directives so debuggers and stack traces point at `.gruv` files
- [ ] Incremental builds and acceptable compile times

## Phase 9: Toolchain

- [ ] `gruv new`
- [ ] `ore.toml` and `ore.lock`
- [ ] `gruv add` and dependency resolution
- [ ] `gruv tree`
- [ ] `gruv test`, and decide how tests are written
- [ ] Stockpile (local cache)
- [ ] Decide: mines, their manifest and dependencies between ores in one
- [ ] The Lode (package registry)

## Phase 10: Trust tooling

- [ ] Ensure diff: what a change did to the rules
- [ ] CI ratchet for `raw` blocks, possible panics and runtime asserts
- [ ] Fuzzer that generates inputs from ensures and tries to make asserts fail
- [ ] A guide for AI agents writing Gruv, including what they may not weaken without asking

## Phase 10b: Strictness levels

- [ ] Decide: the levels and what each one requires (see `toolchain-spec.md`)
- [ ] Decide: loops that are meant to run forever
- [ ] Decide: how dependencies of a strict ore are checked
- [ ] No possible panics
- [ ] Termination checking for loops
- [ ] Termination checking or a ban for recursion
- [ ] No allocation after startup

## Phase 11: Release

- [ ] Check the name: GitHub and its extension list, the `gruv` command, registries, domains, trademarks
- [ ] License
- [ ] Prebuilt binaries and an install script
- [ ] Website with docs and a playground
- [ ] A tutorial
- [ ] A few real programs written in Gruv: a CLI tool, a small game, a server
- [ ] Benchmarks against C and Rust
- [ ] Versioning and a policy for breaking changes
- [ ] Mascot: the gruvrå
- [ ] Later: decide whether to self-host the compiler
- [ ] Later: `comptime`, inspired by Zig
