# Starting point from code-standards/templates/rust/justfile. The recipes are shared; add the
# project's own (run, bench, dist, ...) below them. `just check` is the gate in STANDARDS.local.md.
set shell := ["bash", "-uc"]

# rustfmt's import options (code-standards/rust/STYLE.md S-IMPORTS) are nightly-only, so formatting
# runs on this pinned nightly. Bump it like the toolchain: in its own change.
fmt_toolchain := "nightly-2026-10-13"

# List available recipes
default:
    @just --list

# Build the workspace
build:
    cargo build --workspace

# Format every Rust and TOML file, and sort Cargo.toml dependency tables
fmt:
    cargo +{{ fmt_toolchain }} fmt --all
    cargo sort --workspace --no-format
    taplo fmt

# Apply clippy's automatic fixes, then format
fix:
    cargo clippy --fix --allow-dirty --allow-staged --workspace --all-targets
    cargo +{{ fmt_toolchain }} fmt --all

# The CI gate: run it before you push
check: standards fmt-check clippy doc test deps

# The CI gate with every property test run for 40000 cases instead of 256, which takes
# a few minutes: run it before a release and after touching a stateful type
check-full: standards fmt-check clippy doc test-full deps

# Fail if a managed config file (rustfmt.toml, clippy.toml, taplo.toml)
# differs from code-standards/templates: those are changed upstream, never in the project
standards:
    #!/usr/bin/env bash
    set -euo pipefail
    [ -d code-standards/templates ] || { echo "code-standards submodule missing: git submodule update --init" >&2; exit 1; }
    status=0
    for pair in rust/rustfmt.toml:rustfmt.toml rust/clippy.toml:clippy.toml rust/taplo.toml:taplo.toml; do
        diff -q "code-standards/templates/${pair%%:*}" "${pair#*:}" >/dev/null 2>&1 \
            || { echo "${pair#*:} differs from code-standards/templates/${pair%%:*}: copy it over, or change it upstream" >&2; status=1; }
    done
    exit $status

# Fail on any file `just fmt` would change
fmt-check:
    cargo +{{ fmt_toolchain }} fmt --all -- --check
    cargo sort --workspace --no-format --check
    taplo fmt --check

# Fail on any lint
clippy:
    cargo clippy --workspace --all-targets --all-features --locked -- -D warnings

# Build the docs; any rustdoc warning fails
doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items --locked

# Run every test in the workspace
test:
    cargo test --workspace --locked

# Run every test in the workspace, the property tests for 40000 cases each
test-full:
    PROPTEST_CASES=40000 cargo test --workspace --locked

# Fail on unused dependencies, or on any cargo-deny check in deny.toml:
# advisories, licenses, dependencies not shared through the workspace, sources
deps:
    cargo machete
    cargo deny --locked check

# Install the pinned toolchain from rust-toolchain.toml and the nightly rustfmt
# `just fmt` uses, and off CI the cargo tools other recipes call (CI installs
# those prebuilt) and the git hooks
toolchain:
    rustup toolchain install
    rustup toolchain install {{ fmt_toolchain }} --profile minimal --component rustfmt
    @[ -n "${CI:-}" ] || just _tools

# Fail on a commit message that breaks code-standards/COMMITS.md S-COMMITS: just commit-msg <file>
commit-msg file:
    #!/usr/bin/env bash
    set -euo pipefail
    # Comments and the diff `git commit -v` appends aren't part of the message
    message=$(sed '/^# ------------------------ >8 ------------------------$/,$d' {{ quote(file) }} | grep -v '^#' || true)
    subject=$(printf '%s\n' "$message" | head -n 1)
    fail() { printf 'commit message: %s\n  %s\nSee code-standards/COMMITS.md S-COMMITS.\n' "$1" "$subject" >&2; exit 1; }
    # Merges and fixups are rewritten or generated, not written
    [[ "$subject" =~ ^(Merge|fixup!|squash!|amend!) ]] && exit 0
    [[ "$subject" =~ ^[a-z0-9][a-z0-9_/-]*(,\ [a-z0-9][a-z0-9_/-]*)*:\ [^\ ] ]] || fail "first line must be 'area: summary', area lowercase"
    summary=${subject#*: }
    [[ "$summary" =~ ^[a-z0-9\`] ]] || fail "summary must start lowercase (or with \`code\`)"
    [[ "$subject" != *. ]] || fail "first line must not end with a period"
    (( ${#subject} <= 72 )) || fail "first line is ${#subject} characters, at most 72"
    second=$(printf '%s\n' "$message" | sed -n 2p)
    [[ -z "$second" ]] || fail "second line must be blank"

# Check every commit since `base` against code-standards/COMMITS.md S-COMMITS: just commits [base]
commits base="origin/main":
    #!/usr/bin/env bash
    set -euo pipefail
    status=0
    for commit in $(git rev-list --no-merges {{ quote(base) }}..HEAD); do
        git log -1 --format=%B "$commit" > "${TMPDIR:-/tmp}/commit-msg"
        just commit-msg "${TMPDIR:-/tmp}/commit-msg" || { echo "  in $(git log -1 --format=%h "$commit")" >&2; status=1; }
    done
    exit $status

# Each tool only if it's missing: command:crate
_tools:
    for tool in cargo-machete:cargo-machete cargo-deny:cargo-deny cargo-sort:cargo-sort taplo:taplo-cli; do command -v "${tool%%:*}" >/dev/null || cargo install --locked "${tool#*:}"; done

# Run the gruv CLI through cargo: just run run examples/fib.gruv
[no-exit-message]
[positional-arguments]
run *args:
    cargo run -- "$@"

# Write the C generated for a program to build/, to read it: just c examples/fib.gruv
[no-exit-message]
[positional-arguments]
c file:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo run --quiet -- build "$1"
    folder="build/$(basename "$1" .gruv)"
    echo "wrote:"
    printf '  %s\n' "$folder"/*.[ch]

# Build every program in tests/programs/, every book example and every program of examples/ with ASan and UBSan and run
# it, then build it again and check it for leaks with macOS `leaks`. The canaries are programs
# that are wrong on purpose: the recipe fails if a pass stops finding them.
check-memory:
    #!/usr/bin/env bash
    set -euo pipefail
    [ "$(uname)" = Darwin ] || { echo "check-memory uses the leaks tool of macOS" >&2; exit 1; }
    memory="$PWD/tests/memory"
    # MallocNanoZone=0 keeps ASan from warning about macOS's allocator on stderr, which the
    # tests require to be empty. A finding exits instead of aborting.
    export MallocNanoZone=0
    export ASAN_OPTIONS=abort_on_error=0:detect_stack_use_after_return=1
    export UBSAN_OPTIONS=abort_on_error=0:print_stacktrace=1
    # the first line of a canary is `// <pass>: <what that pass has to say about it>`
    for canary in "$memory"/canaries/*.gruv; do
        read -r _ pass expected < "$canary"
        if output=$(CC="$memory/cc-${pass%:}" cargo run --quiet --locked -- run "$canary" 2>&1) \
            || ! grep -qF -- "$expected" <<< "$output"; then
            printf '%s\nthe %s pass missed %s\n' "$output" "${pass%:}" "$canary" >&2
            exit 1
        fi
        echo "canary $(basename "$canary"): the ${pass%:} pass reports '$expected'"
    done
    for pass in sanitize leaks; do
        echo "== tests/programs and book.md: $pass"
        CC="$memory/cc-$pass" cargo test --locked --test programs
    done

# Check the tree-sitter grammar: its tests, and that every Gruv program in the repo parses.
# Needs the tree-sitter CLI.
grammar:
    #!/usr/bin/env bash
    set -euo pipefail
    scratch=$(mktemp -d)
    trap 'rm -rf "$scratch"' EXIT
    awk -v dir="$scratch" '/^```gruv$/ { file = dir "/book_" ++n ".gruv"; inside = 1; next } /^```$/ { inside = 0 } inside { print > file }' book.md
    # the syntax error in these is the point of the test
    broken='raw_block_cannot_be_pub|raw_inside_a_proc_is_not_allowed|raw_proc_is_gone|raw_c_text_after_proc_mistake_is_not_lexed|raw_unterminated_c_text|string_unterminated|/syntax\.gruv'
    { find "$PWD/tests/programs" "$PWD/examples" -name '*.gruv' | grep -vE "$broken"; find "$scratch" -name '*.gruv'; } > "$scratch/paths"
    cd editors/tree-sitter-gruv
    tree-sitter generate
    tree-sitter test
    tree-sitter parse --quiet --paths "$scratch/paths"
