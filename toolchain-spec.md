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

The language server (the lamp) understands Gruv, and hands what is inside `raw { .. }` and the body of a named `raw` to a C language server, so that completion, hover and diagnostics there are C's own. The compiler writes `#line` directives before each `raw` text, so the generated C file maps back to the `.gruv` one, and clangd can be pointed at the generated file. This is a goal. Handing `raw` text to clangd is not built.

**Built so far:** `gruv lsp` is a language server over standard input and output (Content-Length framed JSON-RPC 2.0, written by hand like `gruv mcp`). It does full text sync, `publishDiagnostics`, `hover` and `definition`. The errors are those of `gruv check`, from the same query, for each open file: the open files are read from the editor and the other `.gruv` files of the folder from disk, the module name is the file name, and a file other than `main.gruv` is checked as part of the program that starts in `main.gruv` if that reaches it (a file that is checked on its own does not get the missing `main` as an error). Compiler lines and columns (from 1, in characters) become the protocol's (from 0, in UTF-16 units); the error code is the diagnostic's `code`, `gruv` its `source`, and the chain its related information. Hover and definition read the parse trees and keep the last ones that parsed, so a syntax error is published and the names still answer, though their places can be off while the text is broken; they do not use the checker's types, so a variable's type is shown where it is written or follows from a literal, a struct literal or a call, and a field or a method has no hover. `editors/lsp.md` has the setup for wend. Not built: completion, rename, formatting, hover with tags, and where a value was moved as a hover.

## Tools for coding agents

Gruv is new, so no model has learned it, and much of what matters in a Gruv program is inferred and not written: what has been moved, what a borrow points at, what still has to be freed. The compiler knows all of it, and `gruv mcp` serves it to coding agents over the [Model Context Protocol](https://modelcontextprotocol.io). Every tool is also a command, for agents and people that only have a shell. This is a draft: `learn`, `search`, `check`, `explain`, `signature`, `c` and `inspect` are built, so all seven tools exist.

| Tool | Answers |
| --- | --- |
| `learn` | How to write Gruv: a short primer for someone who knows Rust and C, the mistakes to expect, and topics with examples |
| `search` | Where the guide, the examples and the standard library cover something |
| `check` | The errors of a file, or of source not yet on disk, as data: a code, and a source location for each link in the chain |
| `explain` | What an error code means, with an example that is wrong and one that is right |
| `inspect` | What the compiler knows at a line or about a name: type, how it is held, whether it was moved, and later what it points at and what must still be freed |
| `signature` | How a function takes its values and what it returns, and later what it changes and whether it reaches `raw` |
| `c` | The C generated for a file, a range of lines, a function or source not yet on disk (whole items, not a loose line), with the Gruv line each part came from |

- **The server tells an agent to call `learn` first.** The primer is short, and the rest is read by topic when needed.
- **What `learn` serves is what the compiler does today**, not what the specs plan. It is built into `gruv`, so it always matches the version, and its examples are compiled by the tests.
- **C exists only for a program that passes `check`.**
- **Built so far:** every kind of error has a stable code (`E0344`, grouped by phase: `E00xx` files, `E01xx` lexer, `E02xx` parser, `E03xx` checker) and a one-line meaning. `gruv check FILE` prints every error of a program, one per broken proc, with its code and a line for each place that led to it (where a value was moved, for a use after move), and `ok: no errors in FILE` on stdout when there are none. `gruv run`, `gruv build` and `gruv build --emit-c` print the errors of a program that does not check in the same form, once each, and exit with 1; the path in them is the file as it was given, where `check` shows the file name of the module. An unknown variable (`E0307`) that is the name of an imported module, or the name before a `.`, says that a module is used as `shapes::item`. `gruv explain CODE` prints the meaning, a program that gives the code, what the compiler says about it, and the same program fixed. A table built into the binary has such a pair for each of the codes that source text can give, which are every code except `E0004` to `E0008` (reading and writing files, starting the C compiler and the program) and `E0009` and `E0010` (asking for C that is not there), and its tests check every entry: the wrong program gives exactly that code and the right one passes `check`. `gruv mcp` is the server, newline-delimited JSON-RPC over standard input and output, written by hand: `initialize` (its instructions tell the agent to call `learn` first), `ping`, `tools/list` and `tools/call`. `gruv learn [TOPIC]` and `gruv search WORDS` are the commands of the other two tools, and `gruv check --json FILE` prints what the `check` tool returns: `{"ok", "errors": [{"code", "message", "at", "chain"}]}` with a `{file, line, column}` for each place. The `check` tool takes `source` (and `imports`, the other files, and `name`) or a `path`. `learn` serves a short primer and one topic for each chapter of `book.md`, built into the binary, so it teaches what the compiler does today and not what the specs plan. `gruv c FILE [--lines A-B | --item NAME]` prints the C of the whole file, of the functions, structs and `raw` items that touch those lines (whole, never a loose line), or of the one named, with a `// from file.gruv:LINES` line before each part. The emitter keeps a source map from the Gruv lines of each function, struct and `raw` item to the lines of C it landed in; statements, prototypes and the runtime are not mapped. It answers only for a program that passes the check, and otherwise prints the errors. The `c` tool takes the inputs of `check` and `lines` (`3-9` or `4`) or `item`, and returns `{"ok", "c", "parts": [{"kind", "name", "gruv": {file, first, last}, "c": {file, first, last}, "text"}]}`, where `c` is the text with the `// from` lines; a program with errors gets the output of `check` and no C. `gruv c FILE --json` prints the same. `gruv signature FILE [NAME]` and the `signature` tool (`source` or `path`, `imports`, `module` for the name of `source`, and `name`, a proc or struct or `module::name`) return `{"ok", "procs": [{"name", "module", "visibility", "raw", "method_of", "params": [{"name", "type", "how", "mark"}], "returns", "file", "line", "end_line"}], "structs": [{"name", "module", "visibility", "open", "abilities", "fields": [{"name", "type", "held"}], "file", "line", "end_line"}]}`, where `how` is `own`, `own_mut`, `borrow` or `borrow_mut` and `held` is `own` or `mut`; without a `name` they cover the entry file. `gruv inspect FILE LINE[:COL]` and `gruv inspect FILE --name X` and the `inspect` tool (`source` or `path`, `imports`, `module`, and `line` with `column`, or `name`) return `{"ok", "proc", "statement", "variables": [{"name", "proc", "file", "type", "how", "reassignable", "writable", "parameter", "declared", "moved", "moved_after", "owner", "last_use"}], "procs", "structs"}`. For a line, `proc` is the proc it is in, `statement` is where the statement it is in starts (the last statement that starts at or before the line, or at or before the column), and `variables` are the variables in scope there: parameters, and `let`s of the statement or before it, in the blocks that are still open. `how` is as for `signature`. `moved` is the state when the statement starts and `moved_after` when it is done, each `{"state": "no" | "some_path" | "every_path", "at"}`, where `at` is the place a use-after-move error would name (on the first path that moved it, for `some_path`); a new value (`c = ..` on a `let mut`) ends a move. `owner` says only `still owned`, `moved`, `moved on some path` or `borrowed, not owned`: nothing is freed automatically yet, so it says nothing about what is due. `last_use` is the last place the variable is used or moved in the proc. For a name, `variables` holds each variable of that name in each proc, with the moved state at the end of its scope, `procs` holds the proc with its `signature` fields and `calls` and `called_by` (as `module::name`, from the checked bodies; a `raw proc` calls nothing that is known), and `structs` has the fields and abilities as `signature` gives them. Whether a struct is pure data is not reported, because the compiler does not know yet. A program with errors gets the errors as `check` gives them, for a line only the ones at or before it in the entry file (or all, if none is). A line outside any proc, or a name that is not there, is `E0009`. The compiler answers the same question for source text with no file on disk, as data, and it is a module of the `gruv` binary, not a separate library. After an error in a proc the checker goes on to the next proc, but stops at a proc's first error, and an error in the declarations (structs, signatures) stops before any body is checked.

`gruv diff` is the other half: it lists what a change did to the guarantees, such as a new `raw`, `leak` or `.copy()`, or a `func` that became a `proc`, so that an error can't be made to go away unnoticed. Its command-line form is not designed.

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
- What is the form of an error code? (Default taken: `E` and four digits, one per kind of error, by phase, never reused.)
- Should `c` also map single statements, prototypes and the runtime to Gruv lines? (Default taken: no, only whole functions, structs and `raw` items.)
- Should the checker report more than one error in a proc, and the errors of the declarations together? (Default taken: no, one per proc, and the declarations stop the check.)
- What does `signature` say beyond how values are taken and returned? (Default taken: the declaration only, as plain data from the checked program, and `name` matches a proc and a struct alike; what a proc changes and whether it reaches `raw` wait for the checker to know.)
- What does `inspect` say, and where? (Default taken: the variables in scope at the last statement that starts at or before the line, each with its type, how it is held, where it is declared, whether it is moved before and after that statement and where, and its last use; a parameter is declared where its type is written; a name gives every variable of that name; what is due for an owner says only moved or still owned, and what a borrow points at and whether a struct is pure data wait for the checker to know.)
- Which transport does the server speak besides standard input and output, and does it ever serve resources or prompts as well as tools? (Default taken: tools only, over standard input and output.)
- Which file does the language server check a file that is not `main.gruv` against, and what does it do with a file that no program reaches? (Default taken: the program that starts in `main.gruv` if it reaches the file, and otherwise the file alone with the missing `main` left out of its errors, which stops the check of its procs.)
- Should hover and go to definition use the checker's types, and keep working on the old tree while the text is broken? (Default taken: they read the parse trees, and keep the last ones that parsed.)

## Still to check

- GitHub, including its file extension list
- Whether the `gruv` command is taken
- Package registries and domains
- Conflicts with the toolchain terms
- Trademarks
