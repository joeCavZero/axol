# Fire in the editor

`axol lsp` is a language server: an editor starts it, and while you type, before
you save, it

- shows the errors of [`axol check`](projects.md#checking-without-running);
- shows what a name is, with its [documentation](comments.md), when the mouse is
  over it (*hover*);
- goes to where a name was declared, in another file, library or the std too (*go
  to definition*);
- lists what the file declares (*document symbols*: the Outline of VS Code);
- offers [what can be written next](#completion);
- shows the [parameters of the call](#arguments) you are writing.

Nothing of your program runs.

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
| inside `.axol/`                                                   | not checked: it is a library that was downloaded. Its names are known all the same |

If the project's `axol.toml` is invalid, its problem is shown in the first line
of the file, and nothing else is checked until it is fixed.

## Which errors it sees

The same as `axol check`: syntax errors, names that do not exist, assignments
to a `const`, and `import("...")` of something that is not there or can't be
imported.

It checks after 150 ms without changes. When you save, or when the editor tells
that files changed on disk, it checks all the open files again, so an import
starts working when the file it names is created.

## Which errors it does not see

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

## What it knows about names

Names work while the file is incomplete or has errors: what is declared in the
other lines is still found.

| The name                      | What it leads to                                         |
|-------------------------------|----------------------------------------------------------|
| `area`                        | the declaration that is seen from there                  |
| `shapes:area`                 | the one in the module, by the imports and by other names, such as `_square:area as area;` |
| `import("/shapes")`           | the text of the import leads to the file                 |
| `p.x`, `p.move()`             | the field or method, if the type of `p` is known         |
| `Point:{x = 1}`               | `x` is the field                                         |
| `io:println`, `throw`, `is`   | the description of the std: [see below](#the-std)        |
| `v.push(1)`, `"a".len()`      | the [method](methods.md), if it is known what `v` is     |

The type of `p` is known when the file says it, and nothing is guessed:

- it has a type hint: `p: Point`, `p: geo:Point`, `p: vec[int]` or `p: Point|nil`;
- it is a `var` or `const` whose value is `Point(...)`, `Point:{...}`, a string,
  `[...]`, `{...}`, a call of a function that says what it returns
  (`func make() -> Point`, and all those of the std), or another name whose type
  is known. If a `var` gets another value anywhere in the file, only
  a type hint counts;
- it is the `self` of a method.

Members come from the supertypes too. When one of those is not known, a member
that the type does not have itself has no answer: it could be there.

What has no answer:

- fields without a type hint: in `line.start.x`, `start` needs one;
- the items of a `vec` or `map`, and the variables of a `for each`;
- the value of an operator, an `as` or a `try`: in `const f = try fs:open(...)`,
  `f` needs a type hint, `const f: fs:File = ...`;
- the names of a module that start with `_`, from another file.

A file that is open counts as it is in the editor, even if it was not saved. The
others are read from the disk.

## Completion

It uses the text that is in the editor, complete or not. What it offers depends on
what is before the cursor:

| Before the cursor                      | What it offers                                  |
|----------------------------------------|-------------------------------------------------|
| `va`                                   | the names seen from there, the ones of Axol (`import`, `throw`, `is`, `impls`) and the reserved words |
| `io:`, `geo:shapes:`                   | what the module shows to other files            |
| `p.`, if the type of `p` is known      | the fields and methods of the type, and the [methods](methods.md) of every object |
| `x.`, if it is not                     | [everything it could be](#when-the-type-is-not-known) |
| `Point:{`                              | the fields of the type                          |
| `import("`                             | the std, and the files and libraries that this file can import |
| `a: `, `-> `, `x as `                  | the types of the language, those seen from there, and the modules that may have some |
| `type A: `                             | the same, without the types of the language, which can't be extended |
| `for `, and `for each v `              | `each`, and `in`                                |

In a comment, in any other string, and where a new name goes (after `var`, `func`,
`type`, `for each`, `as`...), it offers nothing.

- What is nearest comes first: the names of the function, the ones of the file, the
  ones of Axol and then the reserved words. A name that is declared twice is there
  once: the one that would be used.
- The whole word at the cursor is replaced, not only what is before it.
- A function is written without its `()`, since it may be a value too:
  `v.transform(double)`. Its parameters are shown next to it.
- `/...` files are only there if this one can import them: not the entry file, nor
  the private files of another folder. They are looked for on the disk, so one that
  was not saved yet is not there.

### When the type is not known

Fire only knows the type of a value when the program runs, and for the editor
there is [not always a way to tell](#what-it-knows-about-names). In

```fire
func show(x) {
    x.
}
```

`x` can be anything. The list then has the methods of all the values of the std, each
one with the types that have it next to it (`split`, `string`), and the fields and
methods of the types **of this file**. So:

- being in the list does not mean that `x` has it;
- what is in the types of other files is not there, although `x` could be one.

A type hint, `x: string`, is enough to get only what it has.

## Arguments

After the `(` and each `,` of a call, it shows the signature of the function, its
documentation and which parameter you are writing.

- The object of a method is not an argument: `p.move(` starts after `self`.
- `Point(` shows the parameters of its [`__new`](constructors.md), which may be the
  one of the type it extends. A type without one shows nothing.
- A last parameter with `...` takes all the arguments that are left.
- It shows nothing if it is not known which function is called: `x.move(` with an
  `x` of unknown type.

## The std

The std is native, so it has no Fire code to show. Axol has files that describe
it instead: a declaration for each function, type and method, with its types and
documentation, and nothing inside. *Hover* shows them, and *go to definition* opens
them. For a method, *hover* also says which type it is of.

For the editor to open them, Axol writes them the first time you go to one, in
`axol/std-<version>` in the folder where your system keeps caches:
`~/.cache` (or `$XDG_CACHE_HOME`), `~/Library/Caches` on macOS or `%LOCALAPPDATA%`
on Windows. Changing or deleting them has no effect on your programs.

"Optional: `name`." at the end of a description says which parameters can be left
out: Fire has no syntax for it.
