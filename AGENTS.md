# AGENTS.md

Gruv is a language that compiles to C23. It is in the design stage and the spec is the main artifact. A V0 compiler for a small subset of the language is in `src/`, written in Rust.

## Read these first

- [`language-spec.md`](language-spec.md): the language spec, and the source of truth. Read it before answering questions about the language or writing gruv code.
- [`trust-spec.md`](trust-spec.md): a proposal for tags (`Type[tags]`), `func` and `proc`, and checking program logic at compile time. It is not part of the language spec yet.
- [`toolchain-spec.md`](toolchain-spec.md): the toolchain draft (`gruv` commands, ore layout, themed terms). Commands stay plain; themed names are for concepts only.
- [`docs/guide.md`](docs/guide.md): the user-facing documentation page.
- [`README.md`](README.md): the overview and a short example.
- [`GOAL.md`](GOAL.md): the plan and rules for an unattended build run. Its rules apply only during a run.

## Things will change

**The language is a draft. Names, syntax, semantics and the standard library can and will change over time**, including the toolchain's commands and terms. The language is called Gruv, files use `.gruv` and the command is `gruv`; the name checks listed in `toolchain-spec.md` are still pending. The spec's *Open questions* list shows what is undecided. Don't treat any detail as final, and don't invent behavior the spec doesn't state: say it's undecided.

## Keep the docs in sync

When a change affects the language, update the docs as part of the same change, not later:

1. Edit `language-spec.md` (or `toolchain-spec.md` for toolchain changes, or `trust-spec.md` for the proposal) first. They are the source of truth.
2. Update `docs/guide.md` and `README.md` wherever they describe the changed behavior, including their examples.
3. Update the *Open questions* list: tick off what is resolved and add what is new.
4. If this file's pointers or rules go stale, fix them too.

If the docs disagree with each other, the spec wins. Fix the others to match it.

The V0 compiler lags the spec. The spec, the guide and the README describe the direction and say where the compiler differs (frozen data and enums are built, but not generic types, `Maybe`, `Result` or `?`). `book.md` describes only what the compiler does today, and its `gruv` code blocks are compiled by the tests, so change them only when the compiler changes.

## Holes

When you find a way the design or the checker could accept an unsafe program, or reject a safe one, add it to [`HOLES.md`](HOLES.md) as you find it. Write the program that shows it in `tests/programs/` once its behavior is decided, and update the entry's status.

## Code standards

Rules live in `code-standards/` (a submodule). Read `code-standards/<language>/` before writing or reviewing code in that language, and `STANDARDS.local.md` for what is specific to this project.
Use the `review` skill to review a change and the `commit` skill to commit. Run `review` on your own changes before you call any code change done.
