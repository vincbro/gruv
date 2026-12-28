# Gruv

A small systems language that compiles to C23. It keeps C's performance and adds a checked ownership model, with no hidden copies, no hidden frees and no null.

> **Status: draft.** Gruv is being designed, and the syntax and semantics will change. There is an early V0 compiler for a small subset: procs, primitive types, `let`, `if`, `while`, structs of plain data with moves, borrows and `copy`, enums with data, `match` and `if ... is`, `Maybe` and `Result` with `?` and handler blocks, string literals, and `raw` functions with C bodies, which is how a program prints for now (`tests/programs/raw_hello.gruv`). Try it with `cargo run -- run examples/fib.gruv`, `examples/stats.gruv` for structs, `examples/shapes.gruv` for enums and `match`, or `examples/levels/main.gruv` for a program in two files. [The book](book.md) walks through what works today. Source files use the `.gruv` extension.

## Ideas

- **Visible intent.** `&` lends, `@` gives and `mut` grants write access, and every written type carries its mark, numbers too (`@usize`). Nothing is silently copied or cloned.
- **Ownership manages lifetimes, not exclusive mutation.** Within a thread, several mutable borrows may coexist.
- **Explicit cleanup.** There is no RAII. You `free`, move or `leak` every owner, and the compiler fails the build if a path doesn't (`E0400`). `defer` runs a cleanup at every exit. The V0 compiler does this for every pointer, and for structs and enums that hold one.
- **One mental model.** Stack and heap values follow the same rules.
- **No null.** Absence is `Maybe<T>`, and failure is `Result<T, E>`.
- **Unchecked work is marked.** C interop and raw pointers live in `raw` blocks and functions. A `raw` function is trusted, like `unsafe` in Rust, and is the first place to look when something breaks.
- **Pure and effectful are different keywords.** A `func` has no side effects and a `proc` may have any, so a reader can see which is which. The V0 compiler checks that a `func` calls only funcs and `raw` functions and takes no `&mut`.
- **Frozen data.** `#a` freezes an owned value of pure data (numbers, enums and structs of them), which can then be passed to any thread with no lock. The V0 compiler has `#a` and the type `#T`, for numbers, structs and enums (there are no threads yet).
- **Checked logic (proposed).** Tags in brackets, such as `@u8[<= 64]`, say what is known about a value, and the compiler rejects code that could break them. See the [trust spec](trust-spec.md).
- **Plain C output.** The compiler enforces ownership and lifetimes at compile time and emits ordinary C23, with generics monomorphized (the V0 compiler has generic structs, enums and procs, and `Maybe` and `Result`).

Rust is still the stronger choice when you want safety. Gruv trusts the developer to manage memory and has the compiler check it.

## Toolchain

One command, `gruv`, with plain verbs. The themed names (ore, the Lode, mine, smelter) stay out of the way.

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
gruv mcp      # serve the compiler to a coding agent (built)
```

`gruv mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server with `learn`, `search`, `check`, `explain`, `signature`, `c`, `inspect` and `diff`, so an agent that has never seen Gruv can learn it from the compiler. Register it with `claude mcp add gruv -- gruv mcp`; see [the guide](docs/guide.md#using-gruv-from-a-coding-agent).

The name comes from the Swedish word for a mine, and from the *gruvrå*, a mine spirit from folklore.

## A taste

```c
pub proc set_title(player: &mut Player, title: @String) {
    let old = player.title.replace(Maybe::Some(@title));
    @old.free();
}

proc main() @Result<@i32, @AllocError> {
    let name = String::from("Ada")?;       // `?` passes failure up
    let hero = mut player::new(1, @name);  // name is moved
    defer @hero.free();

    let backup = hero.clone()?;            // explicit, can fail
    defer @backup.free();

    hero.level_up();
    backup.print();                        // still level 1
    return Result::Ok(0);
}
```

## Documentation

- [Guide](docs/guide.md): a tour of the language.
- [Language spec](language-spec.md): the full draft, including open questions.
- [Toolchain spec](toolchain-spec.md): the `gruv` command, ores, mines and naming.
- [Trust spec](trust-spec.md): a proposal for tags, `func` and `proc`, and checking program logic at compile time.
- [AGENTS.md](AGENTS.md): notes for AI agents working in this repo.

## Contributing

The spec is the source of truth. When you change the language, update `language-spec.md`, then the guide and this README to match. Standards for code in this repo come from the `code-standards` submodule, so clone with `--recurse-submodules`:

```
git clone --recurse-submodules git@github.com:vincbro/gruv.git
```
