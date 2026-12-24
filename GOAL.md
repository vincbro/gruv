# Goal

Build as much of Gruv as we can while nobody is watching. When the run is over there is a stack of pull requests on GitHub, each one passing the gate on top of the ones below it, and a `REPORT.md` that says what works, what doesn't and what needs a decision.

A working, smaller language beats a bigger, shaky one. **A program the compiler accepts must be safe.**

## Start a run

1. Plug the Mac in and leave the lid open. It sleeps after a minute, so run `caffeinate -dimsu` in another pane and leave it.
2. Start a fresh Claude Code session in the main checkout and switch to auto mode.
3. Paste:

```text
/goal Follow GOAL.md. You coordinate: run the lanes in parallel with subagents in worktrees, and join finished branches into one stack of pull requests. Met only when every step in the status table of REPORT.md is `done` or `blocked`, and your latest messages show that table, the open pull requests in stack order from `gh pr list`, `just check`, `just check-memory` and `just grammar` passing on the top branch of the stack, and a clean `git status` there.
```

4. Stay until the first pull request is open, in case a push asks for permission.

A usage limit pauses the goal, and it resumes when the limit resets. If the session closes, `claude --continue` brings the goal back.

## The work

Three lanes can run at the same time. Steps within a lane go in order, and a step starts when everything it needs is in the stack.

```text
S0 ─┬─ C1 ─ C2 ─┬─ C3 ─ C4 ─ C5 ─ C6 ─┬─ C7 ─ C8        compiler
    │           │                      └─ C9
    │           └─ T1 ─┬─ T2                             tools
    │                  └─ T3   (also needs C4)
    └─ P1        P2 after C7,  P3 after every C step      proving
```

| Step | Lane | What | Needs |
| --- | --- | --- | --- |
| S0 | coordinator | The plan itself | |
| C1 | compiler | Split the checker | S0 |
| C2 | compiler | The compiler as a library | C1 |
| C3 | compiler | Control flow and evaluation order | C2 |
| C4 | compiler | What is already decided | C3 |
| C5 | compiler | Enums | C4 |
| C6 | compiler | Generics | C5 |
| C7 | compiler | Ownership | C6 |
| C8 | compiler | Borrows that last | C7 |
| C9 | compiler | Abilities and loops | C6, and C8 for `for (&xs)` |
| T1 | tools | MCP | C2 |
| T2 | tools | Language server | T1 |
| T3 | tools | Guarantee diff | T1, C4 |
| P1 | proving | Memory checks | S0 |
| P2 | proving | Standard library | C7, and C8 for returned borrows |
| P3 | proving | Attack the compiler | each C step, as it lands |

The compiler lane is one chain because its steps change the same files. The other lanes mostly add new files, which is what makes them safe to run beside it.

### S0. The plan

Commit what is uncommitted in the main checkout on `run/plan`, push it and open the first pull request against `main`.

### Compiler lane

**C1. Split the checker.** `src/check.rs` into modules, with no change in behaviour. `src/check/raw.rs` is not declared as a module, so delete it or wire it in.
*Done when:* the tests pass unchanged.

**C2. The compiler as a library.** It can be queried, not only run. Every error has a code and a source location for each link in its chain (moved here, used here). A check reports the errors of every function and item, not only the first. The emitter keeps a source map from Gruv lines to C.
*Done when:* a test gets two errors with codes from one file, and the C of one function by its lines.

**C3. Control flow and evaluation order.** Track moves over a control flow graph instead of while walking the syntax tree. Run arguments, operands and fields left to right.
*Done when:* the old tests pass, and a test shows the order.

**C4. What is already decided.** `func` and `proc` with the func rules, `raw` without `proc`, pure data worked out from the fields, and `#a` freezing.
*Done when:* a func that calls a proc or takes `&mut` is rejected, freezing a struct with a pointer is rejected, and no `raw proc` is left.

**C5. Enums.** Variants with data, `match`, `if ... is`, `==` on plain enums if a default is needed.
*Done when:* a missing variant and use of a consumed value are errors, and a shapes example runs.

**C6. Generics.** Monomorphized functions, structs and enums, `Maybe`, `Result`, `?`, handler blocks, `out` and `? (rest)`.
*Done when:* the generics examples in the spec behave as it says.

**C7. Ownership.** `@*T` and heap allocation, `free`, `leak`, "freed, moved or leaked on every path", generated cleanup, `defer` and `defer (&output)`. `*c::void` stops being `Copy`.
*Done when:* use after free, double free and a forgotten owner don't compile, on branches, loops and early returns too.

**C8. Borrows that last.** Keys and invalidation from `trust-spec.md`: `let view = &p`, returned borrows, borrowed and stored fields. Keys only, no tags. Write at least 30 programs first, both unsafe ones and safe ones that must not be rejected.
*Done when:* those programs behave, and `REPORT.md` lists the safe programs that are still rejected.

**C9. Abilities and loops.** Abilities with type arguments and bodies, `has Eq` and the other generated ones, operators through abilities, fixed-size arrays, `for` over ranges and collections, labeled breaks.
*Done when:* `==` on a struct works through `has Eq`, and each loop form in the spec that doesn't need `List` runs.

### Tools lane

**T1. MCP.** `gruv mcp` and the same as commands, as in *Tools for coding agents* in `toolchain-spec.md`: `learn`, `search`, `check`, `explain`, `inspect`, `signature` and `c`. The primer and the topics come from the book and are built into the binary.
*Done when:* every error code has an example the tests compile, `c` returns the C for any function in the tests, and a fresh agent that has only the MCP, in an empty folder, writes a working program with structs and borrows. If that test needs a permission prompt, mark that part `blocked`.

**T2. Language server.** `gruv lsp` on the same queries as the MCP: errors, hover (what `inspect` says) and go to definition. The person's editor is wend: put the setup in a README, and they add it to their own config.
*Done when:* a test drives it through a diagnostic, a hover and a definition.

**T3. Guarantee diff.** `gruv diff` and its MCP tool: what changed between two versions of a program in terms of guarantees. New `raw` and `.copy()`, a `func` that became a `proc`, a dropped freeze, a parameter that now moves or borrows mutably, and `leak` once C7 is in.
*Done when:* each of those has a test, and unchanged code gives an empty diff.

### Proving lane

**P1. Memory checks.** `just check-memory`: every program in `tests/programs/` and `book.md` that compiles is built with AddressSanitizer and UBSan (a `CC` wrapper is enough), run, and checked for leaks with macOS `leaks --atExit`.
*Done when:* it passes, and fails on a C program with a double free or a leak.

**P2. Standard library.** `std/` in plain Gruv on top of `raw`: `Box`, `List`, `String`, `io`, shaped after Rust's `std`. Without C8, only the parts that return owned values.
*Done when:* three programs in `examples/` use it, `just check-memory` covers `examples/` too, and they pass: a word counter, a todo list and a small simulation.

**P3. Attack the compiler.** After each compiler step lands, write programs that try to get an unsafe one accepted or a safe one rejected, combining it with earlier features, at least 50 in all. A small fix comes with its test, and the rest goes to `HOLES.md`. At the end, give fresh agents, with only the MCP, at least ten programming tasks, record where they get stuck, and fix the errors and `learn` topics that misled them.
*Done when:* every program is in `tests/programs/` or behind an entry in `HOLES.md`, and `REPORT.md` says how many tasks the agents solved and what tripped them.

## Left out

Tags, `ensure` and ranges (the rest of `trust-spec.md`), typed holes, threads, `gruv new`, packages, and the formatter. They wait for us to talk.

## Branches, worktrees and the stack

**The stack is one line of pull requests on top of `main`, in the order branches finish.** Work is parallel, and joining is one at a time.

- **Slice the steps.** A slice is a few hundred lines that pass the gate on their own. Each is one branch and one pull request. Small ones are easier to review and collide less.
- **Start a slice** from the top of the stack: `git worktree add .worktrees/<step> -b run/<step>-<name> <top>`. Then, since a new worktree has an empty submodule, take it from the main checkout (`$main`), with no network:

  ```sh
  git -C .worktrees/<step> -c protocol.file.allow=always \
    -c submodule.code-standards.url="$main/code-standards" submodule update --init
  ```

- **Join it** when it is done: merge the current top into it, resolve, run the gates, push, and open the pull request with the old top as its base. It is now the top. Two lanes may take the same flag number: the joining branch renumbers its own.
- **A branch with an open pull request never changes.** No rebase and no force push. A fix to something lower is a new branch on top.
- **Push over HTTPS**, since SSH has no key when nobody is there:

  ```sh
  git -c url."https://github.com/".insteadOf="git@github.com:" \
    -c credential.helper= -c credential.helper='!gh auth git-credential' \
    push -u origin <branch>
  ```

- **Open it** with `gh pr create --base <old top> --head <branch>`. Then show the chain on GitHub with `gh stack link <every pr number, bottom to top>`, using numbers so it doesn't push. If linking fails, note it and go on: the bases already make it a stack.
- **A pull request says** what and why, which flags it adds, a command to try it, and what it sits on.
- **Write every `@` in backticks** in commit messages and pull requests. Gruv is full of them, and GitHub notifies whoever has that username.
- Once a branch has joined, remove its worktree (`git worktree remove --force`, needed because of the submodule) and switch the main checkout to the new top, so that it has the current `GOAL.md` and tools. Only ever remove worktrees the run made.
- **A gate can fail for a bug that was there before the branch**, such as a property test that only samples. Fix it in a branch of its own on top, commit the case it saved, and join after that.
- If a push or a pull request is refused, don't work around it. Keep stacking locally, say so in `REPORT.md` and open them later.

## Agents

- **The main session coordinates.** It starts the agents, joins branches, opens pull requests and keeps `REPORT.md`. It doesn't write feature code, which keeps its context small over a long run. It works in a worktree with `git -C` or a subshell, and never `cd`s into one, since the session then stays there.
- **At most one agent per lane, three at once**, each in its own worktree. Give it the step, the slice and the worktree path, and tell it to read `GOAL.md`. It uses absolute paths and `git -C`, commits, and doesn't push. It reports when the slice is done, and gets the next one.
- When an agent dies, its commits and worktree are still there. Start a new one on them.
- The agent tests of T1 and P3 use fresh agents of their own, with nothing but the MCP.

## Rules

These apply during a run. Where they disagree with the `commit` and `review` skills or with `AGENTS.md`, these win.

### Never stop to ask

- Don't ask a question, use a question tool or end a turn to wait for an answer. Nobody is there.
- **Undecided in the spec:** take the simplest choice that is safe and easiest to change later. Write it in the spec as a default that is not decided, add it to *Open questions*, and give it a numbered flag in `book.md`.
- **Decided in the spec:** build it as written. Never change a decision to make the code easier. If it can't work, that is a hole: write it in `HOLES.md` with the program that shows it, and mark what depends on it `blocked`.
- **Unsure whether a program is safe:** reject it, and record the rejection in `HOLES.md`.

### Git

- Commit without asking. Small commits, messages as in `code-standards/COMMITS.md`, checked with `just commit-msg`.
- Push only `run/*` and `wip/*` branches. Never push to `main`, and never merge or close a pull request.
- Never rewrite or discard commits.

### Stay inside

- Write only in this repo (worktrees are in `.worktrees/`) and the session's scratchpad. Install nothing outside what `just toolchain` installs. `just grammar` needs the `tree-sitter` CLI, which is on this machine already.
- No new dependencies, except `serde` and `serde_json` for the MCP and the language server. If another seems needed, do without and flag it.
- Don't edit `code-standards/`, `rustfmt.toml`, `clippy.toml` or `taplo.toml`.
- Stop only processes the run started.

### Quality

- For each slice: write the programs that must pass and must fail first, then the code.
- A slice is ready to join when `just check` and `just grammar` pass (and `just check-memory` once P1 is in), the spec, guide, README, `book.md` and `TODO.md` say what is true, and the `review` skill has run on it.
- **After a review, don't ask what to implement.** Fix every finding. A finding that is a design question becomes a flag. In a slice that only moves code, a finding about code that was only moved is noted in `REPORT.md` and left.
- A compiler slice also updates the tree-sitter grammar. Once T1 is in the stack, it isn't ready until the MCP knows about it too: `learn` teaches the feature, `explain` covers its errors, `inspect` shows what it added and `c` maps its output.
- Never delete a test, loosen its expectation or add an `allow` to get a gate green. If a language change makes a test wrong, the commit says why.
- If a gate fails for a reason outside the repo (a new advisory, no network), note it in `REPORT.md`, run the other recipes and go on.

### When stuck

- After three different approaches to the same problem have failed, stop on it. Commit the attempt to a `wip/<step>` branch, push it without a pull request, write up what was learned in `HOLES.md`, mark the step `blocked` and give the lane the next step that doesn't need it.
- A blocked step can be split: finish and mark the parts that work.

### Keep your place

- `REPORT.md` lives in the main checkout and is not committed until the end, so it is never in two branches. Update it after every join.
- After a context summary or in a new session, read this file, `REPORT.md`, `git worktree list` and `gh pr list` before doing anything else.

## REPORT.md

Written for someone who has been away for a few days, newest state first and short enough to read over one coffee:

1. **Where it stands:** what you can write and run now, with one program to try and its command.
2. **Decide these:** the flags, most expensive to change first, each with the default taken and why.
3. **Blocked and broken:** what didn't work, and known holes.
4. **Review first:** the pull requests where a mistake would matter most.
5. **Status:** a table of every step: `todo`, `doing`, `done` or `blocked`, with its pull requests.

The last pull request of the run adds it to the repo (`git add -f REPORT.md`).

## After the run

Read `REPORT.md`, then the pull requests from the bottom up. Merge with merge commits, from the bottom, or the whole stack at once with `gh stack merge`.
