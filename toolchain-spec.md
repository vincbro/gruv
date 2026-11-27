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

## Open questions

- Should one repository be able to hold several ores? (Proposed: yes)
- How is a mine's manifest structured?
- How do ores in a mine depend on each other?

## Still to check

- GitHub, including its file extension list
- Whether the `gruv` command is taken
- Package registries and domains
- Conflicts with the toolchain terms
- Trademarks
