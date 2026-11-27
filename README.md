# Gruv

A small systems language that compiles to C23. It keeps C's performance and adds a checked ownership model, with no hidden copies, no hidden frees and no null.

> **Status: draft.** Gruv is being designed. There is no compiler yet, and the syntax and semantics will change. Source files use the `.gruv` extension.

## Ideas

- **Visible intent.** `&` lends, `@` gives and `mut` grants write access. Nothing is silently copied or cloned.
- **Ownership manages lifetimes, not exclusive mutation.** Within a thread, several mutable borrows may coexist.
- **Explicit cleanup.** There is no RAII. You `free`, move or `leak` every owner, and the compiler fails the build if a path doesn't.
- **One mental model.** Stack and heap values follow the same rules.
- **No null.** Absence is `Maybe<T>`, and failure is `Fate<T, E>`.
- **Unchecked work is marked.** C interop and raw pointers live in `raw` blocks.
- **Plain C output.** The compiler enforces ownership and lifetimes at compile time and emits ordinary C23, with generics monomorphized.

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
gruv tree     # show the dependency tree
```

The name comes from the Swedish word for a mine, and from the *gruvrå*, a mine spirit from folklore.

## A taste

```c
pub func set_title(player: &mut Player, title: @String) {
    let old = player.title.replace(Maybe::Some(@title));
    @old.free();
}

func main() @Fate<@i32, @AllocError> {
    let name = String::from("Ada")?;       // `?` passes failure up
    let hero = mut player::new(1, @name);  // name is moved
    defer @hero.free();

    let backup = hero.clone()?;            // explicit, can fail
    defer @backup.free();

    hero.level_up();
    backup.print();                        // still level 1
    return Fate::Ok(0);
}
```

## Documentation

- [Guide](docs/guide.md): a tour of the language.
- [Language spec](language-spec.md): the full draft, including open questions.
- [Toolchain spec](toolchain-spec.md): the `gruv` command, ores, mines and naming.
- [AGENTS.md](AGENTS.md): notes for AI agents working in this repo.

## Contributing

The spec is the source of truth. When you change the language, update `language-spec.md`, then the guide and this README to match. Standards for code in this repo come from the `code-standards` submodule, so clone with `--recurse-submodules`:

```
git clone --recurse-submodules git@github.com:vincbro/gruv.git
```
