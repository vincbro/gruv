# Project standards

What is specific to this project. The shared rules are in `code-standards/`. Where this file disagrees with them, this file wins.

## Status

gruv is at the language-design stage, with a V0 compiler written in Rust. The Rust tooling from `code-standards/templates/` is installed, without the commit-message hook or the CI workflow.

## Commands

- **Gate** (must pass before any change is done): `just check`
- **Full gate** (property tests run for many cases): `just check-full`
- **Memory checks** (macOS only, not part of the gate): `just check-memory`

An end-to-end test is a `.gruv` file in `tests/programs/` whose first line says what should happen. See `tests/programs.rs`.

`just check-memory` runs the same tests twice with another `CC`: the programs built with ASan and UBSan, then checked for leaks with macOS `leaks`. The wrappers are in `tests/memory/`, and so are the canaries, programs that are wrong on purpose and that a pass has to catch. Two leaks go unreported: memory that a live variable still points at when the program panics, and anything in a program whose raw C calls `_exit`, which skips the check.

## Overrides

- **S-NAMES-TYPES and S-NAMES-ABBREVIATIONS:** the usual compiler abbreviations are allowed: `Expr`/`expr`, `Stmt`/`stmt`, `Proc`/`proc`, `Param`/`param`, `Op`/`op`, `ty`, `ir` and `ast`, alone, in plurals and in compounds such as `BinaryOp`. They are read more easily in a compiler than their long forms.
