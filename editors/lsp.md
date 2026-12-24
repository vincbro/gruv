# gruv lsp

`gruv lsp` is a language server for Gruv. It speaks the [Language Server Protocol](https://microsoft.github.io/language-server-protocol/) on standard input and output, so any editor that runs language servers can use it. It is a draft, like the language.

## What it does

- **Errors.** The errors of `gruv check`, for each open file, with their codes (`E0344`) in the diagnostic's `code` and `gruv` as its `source`. Each place that led to an error, such as where a value was moved, is in the diagnostic's related information. It checks again at every change, so it shows the errors of the text in the editor, not of the file on disk. The other `.gruv` files in the folder are the imports, as they are for `gruv check`: an open one is read from the editor and the others from disk. A file that is not `main.gruv` is checked as part of the program that starts in `main.gruv`, if that imports it.
- **Hover.** On a proc: its signature, and how it takes each value (`@` moved in, `@mut`, `&` borrowed, `&mut` borrowed for writing) and what it returns. On a struct: its fields and abilities. On a variable or a parameter: its type, where that is written or follows from the parse tree, and how it is held. On a module name: the module.
- **Go to definition.** Procs and structs, module-qualified names such as `player::spawn` in another file, a module name (to the top of its file), and variables and parameters (to their `let` or their place in the proc's header).

A file with a syntax error still gets its error, and hover and go to definition keep answering from the last text that parsed, so their places can be off while the file is broken. Hover on a field or a method is empty: its type is the checker's to say, and the server does not ask it. Completion, rename and formatting are not built.

## Using it with wend

Build `gruv` so that the command is found, for example from the root of this repo:

```sh
cargo install --path .
```

Then add a server to `~/.config/wend/config.toml`, and list it in the language. The language and its grammar are in [`tree-sitter-gruv/README.md`](tree-sitter-gruv/README.md); add `servers` to that `[languages.gruv]` table:

```toml
[servers.gruv]
command = "gruv"
args = ["lsp"]
roots = ["main.gruv"]

[languages.gruv]
endings = [".gruv"]
grammar = "gruv"
servers = ["gruv"]
```

`roots` is the file that marks a project: wend starts the server in the topmost folder above the file that has a `main.gruv`. A program that has no `main.gruv` has no root, so give `roots` the name of the file it starts in instead. If `gruv` is not in the `PATH`, give `command` its whole path, such as `"/Users/you/code/gruv/target/release/gruv"`.

To try it, open a `.gruv` file in wend: for example `examples/` in this repo, or a file with a mistake such as `let x: i32 = true;`. The error is underlined, with its code, and `<space>k` shows what the server says of the name under the cursor. `:lsp` lists the servers that are running and opens the log of one.

## Using it with another editor

Run `gruv lsp` as the server for the language, for files that end in `.gruv`. It takes no options. It uses full text sync, and columns in UTF-16 units, which is the protocol's default.

To see it work without an editor, send it messages by hand: each is a `Content-Length: N` header, an empty line, and N bytes of JSON-RPC. `tests/lsp.rs` is a session that does this.
