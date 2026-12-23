# Gruv Toolchain (draft)

## Name

- **Language:** Gruv
- **File extension:** `.gruv`
- **Command:** `gruv`
- **Theme:** Swedish mining. The *gruvrå*, a mine spirit from
  folklore, is the story behind the name and a possible mascot.

## Principle

Names can be themed, but commands stay obvious.
Nobody should need to learn mining terms to build a project.

## Terms

| Concept            | Name        | Meaning                                  |
|--------------------|-------------|------------------------------------------|
| Toolchain          | `gruv`      | The mine that everything belongs to      |
| Package            | ore         | The thing you fetch and use              |
| Package registry   | the Lode    | A deposit of ore                         |
| Workspace          | mine        | Holds several ores                       |
| Dependency tree    | veins       | How ores connect                         |
| Local cache        | stockpile   | Downloaded ores                          |
| Compiler           | smelter     | Turns raw material into something usable |
| Language server    | lamp        | Shows what's there, such as hover info   |
| Formatter          | polish      | Cleans up code                           |
| Linter             | assay       | Checks what the ore contains             |
| Module             | module      | No themed name; each file is a namespace |

## Commands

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

## The language server and `raw`

The language server (the lamp) understands Gruv, and hands what is inside `raw { .. }` and the body of a named `raw` to a C language server, so that completion, hover and diagnostics there are C's own. The compiler writes `#line` directives before each `raw` text, so the generated C file maps back to the `.gruv` one, and clangd can be pointed at the generated file. This is a goal. Nothing of it is built.

## Ore layout

```text
json/
  ore.toml       # name, version, dependencies
  ore.lock       # exact resolved versions
  src/
    main.gruv
    parser.gruv  # accessed as parser::
```

## Proposed: mines

- A single ore is the simple default.
- A mine lets one repository hold several ores.

## Proposed: strictness levels

An idea, not designed yet. An ore picks how strict the compiler is in `ore.toml`, inspired by NASA's [Power of 10](https://en.wikipedia.org/wiki/The_Power_of_10:_Rules_for_Developing_Safety-Critical_Code) rules for safety-critical code. Each level includes the ones before it. The levels and their contents are only a sketch.

| Level | For | Adds |
| --- | --- | --- |
| Default | Most programs | The normal rules |
| Strict | Services and libraries | No possible panics: overflow, bounds and `assert` must be proven or handled |
| Critical | Embedded and safety-critical code | Every loop must be proven to end, recursion must be proven to end or is banned, no allocation after startup |

A `for` over a finite range or collection is bounded already. A `while` needs something that provably moves towards its exit.

## Open questions

- Should one repository be able to hold several ores? (Proposed: yes)
- How is a mine's manifest structured?
- How do ores in a mine depend on each other?
- Which strictness levels exist, and can single rules be turned on by themselves?
- How is a loop that is meant to run forever, such as a game or server loop, allowed at the highest level?
- Must an ore's dependencies be at least as strict as the ore itself?

## Still to check

- GitHub, including its file extension list
- Whether the `gruv` command is taken
- Package registries and domains
- Conflicts with the toolchain terms
- Trademarks
