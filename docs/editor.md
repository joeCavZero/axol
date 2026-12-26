# Fire in the editor

`axol lsp` is a language server: an editor starts it, and while you type, before
you save, it

- shows the errors and [warnings](projects.md#warnings) of
  [`axol check`](projects.md#checking-without-running), and [fixes](#quick-fixes)
  some of them;
- shows what a name is, with its [documentation](comments.md), when the mouse is
  over it (*hover*);
- goes to where a name was declared, in another file, library or the std too (*go
  to definition*);
- lists what the file declares (*document symbols*: the Outline of VS Code), and
  finds a name in the whole project (*workspace symbols*: `Ctrl+T`);
- finds where a name is used, and [renames it](#renaming) everywhere;
- offers [what can be written next](#completion);
- shows the [parameters of the call](#arguments) you are writing;
- [corrects the imports](#renaming-files) when a file gets another name.

None of this runs your program. In VS Code there are also
[buttons to run it and its tests](#run-and-test), which do it when you press them.

## Setting it up

The editor must start `axol lsp` for `.fire` files and talk LSP with it on
stdin and stdout.

### VS Code

Two extensions: `fire-highlighting`, from the Fire repository, knows the `.fire`
files and their colors; `axol-vscode`, from this one, starts `axol lsp`. Neither
is in the Marketplace, but both are in each release of Axol:

1. [Install `axol`](../README.md#install).

2. Download
   [`fire-highlighting.vsix`](https://github.com/joeCavZero/axol/releases/latest/download/fire-highlighting.vsix)
   and [`axol-vscode.vsix`](https://github.com/joeCavZero/axol/releases/latest/download/axol-vscode.vsix).

3. Install them in this order, since the second one needs the first:

   ```sh
   code --install-extension fire-highlighting.vsix
   code --install-extension axol-vscode.vsix
   ```

4. If VS Code was open, run `Developer: Reload Window` from the Command Palette.

With `axol` in the `PATH`, there is no need to set `axol.path`.

To work on their code, build them instead, with Rust, Node.js and npm. Here,
`<axol>` and `<fire>` are the folders where you have each repository:

```sh
# 1. Axol: the program is <axol>/target/release/axol (axol.exe on Windows)
cd <axol>
cargo build --release

# 2. The colors, first: the other extension needs them
cd <fire>/fire-highlighting
npx @vscode/vsce package --allow-missing-repository --skip-license
code --install-extension fire-highlighting-0.2.0.vsix

# 3. The errors
cd <axol>/axol-vscode
npm install
npx @vscode/vsce package --allow-missing-repository --skip-license
code --install-extension axol-vscode-0.2.0.vsix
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
| the outline of a [closed library](#closed-libraries)              | not checked: it is only to be read               |

If the project's `axol.toml` is invalid, its problem is shown in the first line
of the file, and nothing else is checked until it is fixed.

## Which errors it sees

The same as `axol check`: syntax errors, names that do not exist, assignments
to a `const`, and `import("...")` of something that is not there or can't be
imported.

It shows the same [warnings](projects.md#warnings) too: a member that a module does
not have, and imports and local names that nothing uses, which look faded. They wait
until the file has no syntax error.

It checks after 150 ms without changes. When you save, or when the editor tells
that files changed on disk, it checks all the open files again, so an import
starts working when the file it names is created.

## Which errors it does not see

- What `axol check` does not see either: wrong types, wrong numbers of
  arguments, fields and methods that a value does not have (`x.nme`) and imports
  with a computed path.
- More than one syntax or name error in a file: the compiler stops at the first
  one. Bad imports are all shown, unless the file has an invalid token.
- Files that are not open. `axol check` checks the whole project.
- A new file that was not saved yet, when another one imports it: imports look
  at the disk.
- Code nested too deeply: more than 1000 open `{`, `[` and `(`, more than 5000
  `else` in a row, or an expression of tens of thousands of terms. The file gets
  the warning `code is nested too deeply to check in the editor`. `axol check`
  still tries, but may run out of stack.

## Quick fixes

With the cursor on a problem, the light bulb of VS Code (`Ctrl+.`) offers:

| The problem                                | The fix                                         |
|--------------------------------------------|-------------------------------------------------|
| `unknown value 'math'`                     | add `import("math") as math;` after the last import. There is one for each module it may be: of the std, of the project, or a library |
| a name or member that does not exist       | change it to a similar one: at most two letters of difference, and three suggestions |
| `missing ';'`                              | put it where it is missing                      |
| an import that nothing uses                | remove it, with its `///` comment               |

*Organize Imports* (`Shift+Alt+O`) removes all the imports that nothing uses. It
does not change the order of the others.

Each one changes only what it says, and is not offered if it would cause another
error. The compiler stops at the first error, so solving one may show the next.

## What it knows about names

Names work while the file is incomplete or has errors: what is declared in the
other lines is still found.

| The name                      | What it leads to                                         |
|-------------------------------|----------------------------------------------------------|
| `area`                        | the declaration that is seen from there                  |
| `shapes:area`                 | the one in the module, by the imports and by other names, such as `_square:area as area;` |
| `import("/shapes")`           | the text of the import leads to the file                 |
| `p.x`, `p.move()`             | the field or method, if the type of `p` is known or inferred |
| `m.x`, if `m` is a module     | the same as `m:x`                                        |
| `Point:{x = 1}`               | `x` is the field                                         |
| `io:println`, `throw`, `is`   | the description of the std: [see below](#the-std)        |
| `v.push(1)`, `"a".len()`      | the [method](methods.md), if it is known what `v` is     |

The type of `p` is certain when the file says it:

- it has a type hint: `p: Point`, `p: geo:Point`, `p: vec[int]` or `p: Point|nil`;
- it is a `var` or `const` whose value is `Point(...)`, `Point:{...}`, a string,
  `[...]`, `{...}`, a call of a function that says what it returns
  (`func make() -> Point`, and all those of the std), or another name whose type
  is known. If a `var` gets another value anywhere in the file, only
  a type hint counts;
- it is the `self` of a method.

Otherwise it is [inferred](#types-that-are-not-written), if possible. *Hover*, *go to
definition*, completion and the arguments use that. Renaming, finding uses, the
warnings and the quick fixes do not: they need to be certain.

Members come from the supertypes too. When one of those is not known, a member
that the type does not have itself has no answer: it could be there. Nor do the names
of a module that start with `_`, from another file.

A file that is open counts as it is in the editor, even if it was not saved. The
others are read from the disk.

### Types that are not written

With the mouse over a name that has no type hint, the editor shows the type that the
code gives it:

```fire
var a = 10;               // var a: int
const r = add(1, 2);      // const r: int, from what `add` returns
var p = nil;              // var p: Point|nil, if below there is `p = Point(1, 2);`
var b: uint = f();        // var b: uint: what is written always wins
```

It is only a help: it is not an error or a warning, and changes nothing in
`axol check` or when the program runs. Nothing is written in the middle of the code.

- A `var` has the types of **all** the values it gets, wherever you look at it. An
  `if p == nil` does not change what is shown inside it.
- A function without `->` shows what its `return`s give: `func add(a: int, b: int) -> int`.
  There is a `nil` too, unless its end can't be reached: it ends in a `return`, in a
  `throw(...)`, or in an `if` with an `else` where all the parts do. If it only
  returns `nil`, nothing is added.
- In an operation, the left side decides, as when it runs: `7 / 2` is `int`. If it is
  an object, the type is what its [special method](operators.md) returns.
- `try f()` may be `nil`, and `try f() else x` may be `x`.
- A field has the type of its default value and of all that **its file** gives to a
  member with the same name.
- **What a `vec` or `map` has comes only from the value as it was written.** After
  `var v = [1]; v.push("x");`, it is still `vec[int]`.

The name is shown alone, as `var a`, when the type is not certain:

- if one of the values has a type that is not known: a part of the answer would be
  wrong;
- parameters without a type hint, which can get anything, and what comes from them;
- what the std gives as `any`: `v.pop()`, `m.get(k)`. `v[0]` and `m[k]` are known;
- `a && b` and `a || b`, if one of the sides is not a `bool`: `true && 1` is `1`;
- fields that only get `nil` in their file, and the `var`s of a `mod` that other files
  can change;
- a `var` declared twice at the top of the file, more than eight types together, and
  code that is too long to follow.

A type of another module is shown as this file would write it, `fs:File`. If no name
of the file leads to it, it is only `File`.

## Completion

It uses the text that is in the editor, complete or not. What it offers depends on
what is before the cursor:

| Before the cursor                      | What it offers                                  |
|----------------------------------------|-------------------------------------------------|
| `va`                                   | the names seen from there, the ones of Axol (`import`, `throw`, `is`, `impls`) and the reserved words |
| `ma`, where a value goes               | after all of those, the modules of the std that the file did not import, with `import("math")` next to them. The import is written too |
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
  `v.maps(double)`. Its parameters are shown next to it.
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

## Uses of a name

*Find all references* looks in all the files that `axol check` would check: the
folder of the entry file and `tests/`. For a file on its own, only in it.

- Another name is another declaration: the uses of `area` do not include those of
  `square_area` in `_square:area as square_area;`.
- If a type and one that it extends, or that extends it, have a member with the same
  name, it is the same member.
- An `x.name` is not in the list if the type of `x` is not
  [certain](#what-it-knows-about-names), even if it is inferred: it could be a member
  of anything.

With the cursor on a name, its uses in the file are highlighted, and those that give
it a value look different.

## Renaming

`F2` in VS Code (*rename symbol*) changes a declaration and all its uses in the
project, saved or not. Comments and strings stay as they are.

It tries the change in memory first, and if any name would come to mean something
else, it changes nothing and says where the problem is:
`'total' already exists here (src/main.fire:12)`.

It refuses to rename:

- what is from the std or from Axol, and the words of the language;
- what is declared outside the project, such as in a library, with its code or
  [without](#closed-libraries);
- `self`, names that start with `__`, and the `main` of the entry file;
- the text of an import, which is the name of a file.

The new name can't be a reserved word nor start with `__`.

### What it can't be sure of

- **`x.name` when the type of `x` is not certain.** It may be the member that you are
  renaming, or another one with the same name. VS Code opens a preview, with these
  uses apart, under `The type of the value is not known`, and you choose which ones to
  change. Editors without that preview leave them as they are, and a message says how
  many there are and where the first one is. The same goes for `m:name` when it is not
  known which module `m` is.
- **`impls` compares names.** `u impls Person` looks for the fields of `Person` in
  `u`. If you rename a field of `Person`, the one in the type of `u` does not change
  with it, and the answer may become another.

A file with a syntax error is read as far as it can be understood, so a use that is
in the middle of the broken part may be missed.

Renaming a library changes the library only, and not the projects that use it.

## Renaming files

When a `.fire` file or a folder gets another name or place in the Explorer of VS Code,
the `import("/...")` of the project that led to it change to the new one. VS Code asks
first, and opens the files that changed without saving them.

- An import is known by the file it leads to: `mod.fire` counts as its folder, and a
  folder takes all that is in it.
- The name after `as` stays the same, and so do comments and other strings.
- The imports change even if the new place is
  [private](projects.md#import-paths) to another folder. The error shows up there.
- If nothing can import the new place, such as one outside `src/`, they stay as they
  are, and a message says so.
- `axol.toml` never changes. If the `entry` moves, a message says what to write in it.
- An import that already failed, or with a computed path, stays the same.

Other editors do it if they ask the server before renaming files
(`workspace/willRenameFiles`).

## Run and Test

In VS Code there are buttons over the code:

| Where                                            | Button        | What it does                  |
|--------------------------------------------------|---------------|-------------------------------|
| `func main` of the entry file                    | `▶ Run`       | `axol run` in the project     |
| `func main` of a file that is in no project      | `▶ Run`       | `axol run <file>` in its folder |
| each `func test_...` that `axol test` would run  | `▶ Test`      | `axol test --exact <file>::<function>` |
| the top of a file with tests                     | `▶ Test file` | `axol test --exact <file>`    |

- All open files are saved first.
- They always use the same terminal: what a button started and is still running is
  stopped.
- They run the program of `axol.path`, without a shell, so no name of a file or folder
  can become a command. A name with `${` in it is refused, because VS Code would
  change it.
- In a folder that you do not trust (*Restricted Mode*) there are no buttons, and their
  commands do nothing.

The buttons are commands of the extension, so the server only sends them
(`textDocument/codeLens`) to an editor that asks, with
`"runButtons": true` in `initializationOptions`. It must have two commands:
`axol.run`, which gets the folder and the file (`null` for the project), and `axol.test`,
which gets the folder and the name to give to `--exact`.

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

## Closed libraries

A [library in a `.axol`](libraries.md#closed-libraries) has no code to show either, but
has an outline of each file: what it exports, with the types and the documentation. The
editor uses it as it would use the code, so *hover*, completion, the arguments and the
warnings are the same as with the folder of the library, except that:

- a value that is not a simple literal is not shown;
- a type that the editor could not write in the outline is not known.

*Go to definition* opens the outline. For that Axol writes it in `axol/libraries`, next
to the folder of the std, in a folder for each content that the `.axol` had. Changing or
deleting those files has no effect on your programs. They have no errors, no buttons,
and their names can't be renamed.

When the `.axol` is replaced, the editor reads it again. In editors that do not tell
about files that change on disk, that happens at the next change or save.
