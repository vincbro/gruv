# tree-sitter-gruv

Syntax highlighting for Gruv. It colors what the compiler reads today, plus `func` and `raw` without `proc`, and the C inside `raw` is colored as C. It only parses, so it doesn't need the compiler.

After a change here, run `just grammar` at the root of the repo. It runs the grammar's tests and parses every Gruv program in the repo.

## wend

Add this to `~/.config/wend/config.toml`, with the folder where you have the repo:

```toml
[languages.gruv]
endings = [".gruv"]
grammar = "gruv"
max_width = 100
tab_width = 4

[grammars.gruv.source]
directory = "~/code/gruv/editors/tree-sitter-gruv"
build = "tree-sitter generate && tree-sitter build --wasm --output grammar.wasm"
wasm = "grammar.wasm"
highlights = "queries/highlights.scm"
injections = "queries/injections.scm"
```

Then build it, and the C grammar that `raw` uses:

```sh
wend grammar build gruv c
```

wend doesn't see changes to the folder by itself: `wend grammar build gruv --force` builds it again.
