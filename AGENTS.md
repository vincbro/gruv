# AGENTS.md

Gruv is a language that compiles to C23. It is in the design stage: the spec is the main artifact and there is no compiler yet.

## Read these first

- [`language-spec.md`](language-spec.md): the language spec, and the source of truth. Read it before answering questions about the language or writing gruv code.
- [`toolchain-spec.md`](toolchain-spec.md): the toolchain draft (`gruv` commands, ore layout, themed terms). Commands stay plain; themed names are for concepts only.
- [`docs/guide.md`](docs/guide.md): the user-facing documentation page.
- [`README.md`](README.md): the overview and a short example.

## Things will change

**The language is a draft. Names, syntax, semantics and the standard library can and will change over time**, including the toolchain's commands and terms. The language is called Gruv, files use `.gruv` and the command is `gruv`; the name checks listed in `toolchain-spec.md` are still pending. The spec's *Open questions* list shows what is undecided. Don't treat any detail as final, and don't invent behavior the spec doesn't state: say it's undecided.

## Keep the docs in sync

When a change affects the language, update the docs as part of the same change, not later:

1. Edit `language-spec.md` (or `toolchain-spec.md` for toolchain changes) first. They are the source of truth.
2. Update `docs/guide.md` and `README.md` wherever they describe the changed behavior, including their examples.
3. Update the *Open questions* list: tick off what is resolved and add what is new.
4. If this file's pointers or rules go stale, fix them too.

If the docs disagree with each other, the spec wins. Fix the others to match it.

## Code standards

Rules live in `code-standards/` (a submodule). Read `code-standards/<language>/` before writing or reviewing code in that language, and `STANDARDS.local.md` for what is specific to this project.
Use the `review` skill to review a change and the `commit` skill to commit. Run `review` on your own changes before you call any code change done.
