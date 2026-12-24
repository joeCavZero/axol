# Errors in the editor

`axol lsp` is a language server: an editor starts it, and it shows the errors
of [`axol check`](projects.md#checking-without-running) while you type, before
you save. Nothing of your program runs.

It only shows errors. There is no completion, hover or go to definition.

## Setting it up

The editor must start `axol lsp` for `.fire` files and talk LSP with it on
stdin and stdout.

### VS Code

Two extensions: `fire-highlighting`, from the Fire repository, knows the `.fire`
files and their colors; `axol-vscode`, from this one, starts `axol lsp`. Neither
is in the Marketplace: you build and install them, with Node.js and npm. With the
`fire` and `axol` repositories side by side, and starting in the folder that
holds both:

```sh
# 1. Axol: the program is axol/target/release/axol (axol.exe on Windows)
cd axol
cargo build --release

# 2. The colors, first: the other extension needs them
cd ../fire/fire-highlighting
npx @vscode/vsce package --allow-missing-repository --skip-license
code --install-extension fire-highlighting-0.1.0.vsix

# 3. The errors
cd ../../axol/axol-vscode
npm install
npx @vscode/vsce package --allow-missing-repository --skip-license
code --install-extension axol-vscode-0.1.0.vsix
```

4. If VS Code was open, run `Developer: Reload Window`. In your user settings, set
   `axol.path` to the full path of the program of step 1. It is not needed if the
   `axol` in your `PATH` is a recent one: `axol help` must list `lsp`.

After building Axol again, run `Axol: Restart Language Server`. On Windows, the
server that is open keeps `cargo build` from replacing `axol.exe`: close VS Code
before building, or set `axol.path` to a copy of the program.

See the [README](../axol-vscode/README.md) of the extension for its settings and
for what to do when no errors show up.

### Neovim

In Neovim 0.8 or newer, in `init.lua`:

```lua
vim.filetype.add({ extension = { fire = "fire" } })

vim.api.nvim_create_autocmd("FileType", {
    pattern = "fire",
    callback = function(event)
        vim.lsp.start({
            name = "axol",
            cmd = { "axol", "lsp" },
            root_dir = vim.fs.dirname(event.file),
        })
    end,
})
```

### Helix

In `languages.toml`:

```toml
[language-server.axol]
command = "axol"
args = ["lsp"]

[[language]]
name = "fire"
scope = "source.fire"
file-types = ["fire"]
language-servers = ["axol"]
```

### The log

The server's log goes to stderr, which editors keep in their own LSP log. In VS
Code it is the `Axol` channel of the Output panel.

## Which rules apply

It depends on where the file is, not on the folder the editor was opened in:

| The file is                                                       | What happens                                     |
|-------------------------------------------------------------------|--------------------------------------------------|
| in the entry file's folder (`src/`) or in `tests/` of a project   | the project's rules, as in `axol check`          |
| the `entry` of the project                                        | the same, and it must declare `func main`        |
| anywhere else, or was never saved                                 | it can only import the std; `func main` is not required |
| inside `.axol/`                                                   | not checked: it is a library that was downloaded |

If the project's `axol.toml` is invalid, its problem is shown in the first line
of the file, and nothing else is checked until it is fixed.

## What it sees

The same as `axol check`: syntax errors, names that do not exist, assignments
to a `const`, and `import("...")` of something that is not there or can't be
imported.

It checks after 150 ms without changes. When you save, or when the editor tells
that files changed on disk, it checks all the open files again, so an import
starts working when the file it names is created.

## What it does not see

- What `axol check` does not see either: wrong types, wrong numbers of
  arguments, members a module does not have (`io:prinln`) and imports with a
  computed path.
- More than one syntax or name error in a file: the compiler stops at the first
  one. Bad imports are all shown, unless the file has an invalid token.
- Files that are not open. `axol check` checks the whole project.
- A new file that was not saved yet, when another one imports it: imports look
  at the disk.
- Code nested too deeply: more than 1000 open `{`, `[` and `(`, more than 5000
  `else` in a row, or an expression of tens of thousands of terms. The file gets
  the warning `code is nested too deeply to check in the editor`. `axol check`
  still tries, but may run out of stack.
