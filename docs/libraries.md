# Libraries

A library is an Axol [project](projects.md) that other projects import. What
makes it one is a `mod.fire` in its root of imports (`src/mod.fire` by
default): that file is what the library exports.

```fire
import("@vec2") as vec2;
```

[`examples/libraries`](../examples/libraries) has a project, `game`, that
uses a library, `vec2`.

## Creating a library

```text
axol new --lib vec2   # creates vec2/axol.toml and vec2/src/mod.fire
```

Everything declared at the top of `src/mod.fire` is exported, except names
starting with `_` (see [Visibility](projects.md#visibility)). Other files and
folders of the library are private to it: `mod.fire` re-exports what others
should see.

A library may also have a `src/main.fire`, for a demo or a command. `axol run`
inside the library runs it, and whoever imports the library never sees it.
Without one, `axol run` fails with
`this project is a library: nothing to run (missing src/main.fire)`.

## Using a library

> **A library can do everything your program can.** It runs in the same
> process, with the same std: it can read and delete files, run commands with
> `process` and call native code with `ffi`. Only add libraries you trust.

From anywhere inside the project:

```text
axol add --git github:joeCavZero/vec2                     # its highest version
axol add --git github:joeCavZero/vec2 --version v1.0.0    # a tag
axol add --git https://gitlab.com/ana/physics.git --branch main
axol add --path ../util                                   # a folder
axol add --path libs/shapes.axol                          # a closed library
axol remove vec2
axol update                                               # see "Updating"
axol libs                                                 # shows them all
```

`axol add` writes the library in the `[dependencies]` of `axol.toml` and
installs it. Its name is the one the library gives itself; `--as <name>`
chooses another. If anything fails, the project stays as it was.

Without `--version`, `--branch` or `--commit`, it takes the highest tag of the
form `vX.Y.Z` or `X.Y.Z`; if there is none, the repository's default branch.

The section can also be written by hand, followed by `axol install`. Then
import the library as `"@name"`:

```toml
name = "game"
version = "0.1.0"

[dependencies]
util    = { path = "../util" }
vec2    = { git = "github:joeCavZero/vec2", version = "v1.0.0" }
physics = { git = "https://gitlab.com/ana/physics.git", branch = "main" }
```

Each dependency takes one line. The name is the one used in the import, and
need not be the library's own `name`: it has only `a-z`, `0-9`, `_` and `-`,
and starts with a letter.

| Field     | Meaning                                                                  |
|-----------|--------------------------------------------------------------------------|
| `path`    | the library's folder, or its [`.axol`](#closed-libraries), relative to the folder of this `axol.toml`; it can't be combined with other fields |
| `git`     | the repository: `github:owner/repo`, `https://...` or `ssh://...`        |
| `version` | with `git`: the exact name of a tag                                      |
| `branch`  | with `git`: the name of a branch                                         |
| `commit`  | with `git`: the 40 hexadecimal digits of a commit                        |

`git` needs exactly one of `version`, `branch` and `commit`. Its address
can't hold a password or token; `ssh://git@host/...` is fine.

A `path` library is used where it is: nothing is copied, and its changes show
up in the next run.

## Closed libraries

A library can also be one file, a `.axol`, without its source code. Its author makes
it with [`axol build`](build.md#libraries), and it is used by its path:

```text
axol add --path libs/shapes.axol
```

```toml
[dependencies]
shapes = { path = "libs/shapes.axol" }
```

> **Nobody can read what it does.** Like any library it can do everything your
> program can: delete files, run commands, call native code. With a closed one you
> can't look at the code first, so only use those of people you trust.

It works as the folder of the library would, with `import("@shapes")`, `axol run`,
`axol test`, `axol check` and `axol build`. What is different:

- The libraries that it uses are inside the file: `axol install` has nothing to
  download, and `axol update` nothing to update. For a new version, replace the file.
- Errors in it say the file, the line and the function, but do not show the code.
- The editor knows its names, types and documentation, and
  [opens an outline](editor.md#closed-libraries) in place of the code.
- A new version of Axol may [ask for a new file](build.md#a-new-version-of-axol-may-ask-for-a-new-file),
  which only its author can make. For a library that is open, git is better.
- With `*.axol` in your `.gitignore`, git ignores the file: see
  [In the repository](build.md#in-the-repository).

A folder is always a folder, even if its name ends in `.axol`.

## Files that come with a library

A library can bring more than code: images, data or a native library for
[`ffi`](std/ffi.md). Everything in its folder goes with it. A relative path starts
at the current directory of the program, which is not the folder of the library,
so find the files with [`package:path`](std/package.md). It starts at the folder of
the library's `axol.toml`, wherever it was installed:

```text
sound/
├── axol.toml
├── native/
│   ├── linux-x64/libsound.so
│   ├── macos-arm64/libsound.dylib
│   └── windows-x64/sound.dll
└── src/mod.fire
```

```fire
import("ffi") as _ffi;
import("os") as _os;
import("package") as _package;

const _files = {
    "linux x86_64" = "native/linux-x64/libsound.so",
    "macos aarch64" = "native/macos-arm64/libsound.dylib",
    "windows x86_64" = "native/windows-x64/sound.dll",
};

const _lib = _ffi:open(_package:path(_files[_os:name() .. " " .. _os:arch()]));
```

Commit those files: installing a library never builds or runs anything.

## Git libraries

They are downloaded by the `git` program, which must be installed, to the
`.axol/` folder next to the project's `axol.toml`. Private repositories work
if `git` can already open them without asking for a password.

**`axol install`** makes `.axol/` match the project: it downloads what is
missing, including the libraries that libraries use, and removes what is no
longer used. With nothing missing, it does not use the network. `axol run`
never does, and never installs anything.

**`axol.lock`** has the exact commit of each git library. Once a library is
there, that commit is always the one used, even if the branch goes on or the
tag is moved, so everyone working on the project gets the same files. Only
[`axol update`](#updating) changes it.

| File        | In your repository?                                                    |
|-------------|------------------------------------------------------------------------|
| `axol.toml` | yes                                                                    |
| `axol.lock` | yes: whoever clones the project runs `axol install` and gets the same commits |
| `.axol/`    | no: it has its own `.gitignore`, and `axol install` creates it again   |

A download that is interrupted leaves a folder in `.axol/tmp/`. The commands
that change the libraries delete the ones older than 24 hours.

Only the `axol.lock` and `.axol/` of the project being run count: those of a
library are ignored.

A downloaded library is checked before it is installed, and none of its code
runs. It must have a valid `axol.toml` and a `mod.fire`, no symbolic link that
is broken or leads out of it, and no `path` dependencies, neither to a folder nor
to a `.axol`. Git submodules are not downloaded.

### Updating

`axol update` asks the repositories for news about every git library of the
project, including the ones that libraries use. `axol update <name>` does it
only for that dependency of the project and the ones it has. `axol.toml` never
changes, and if anything fails neither does `axol.lock`.

| Dependency | What `axol update` does                                                 |
|------------|-------------------------------------------------------------------------|
| `branch`   | moves to its newest commit: `vec2: 3f9c2ab81d04 -> b77e01c95a2f`        |
| `version`  | stays, and tells if there is a higher one: `vec2: v1.0.0 (v1.2.0 is available: change version in axol.toml)` |
| `commit`   | stays                                                                   |

If a tag now points to another commit, it warns and keeps the commit of
`axol.lock`. A tag should never move: find out why before trusting the new
one.

The same repository and branch have one line in `axol.lock`. So updating a
library also moves what it shares with others.

### Seeing what is used

`axol libs` shows every library, without using the network:

```text
game 0.1.0
├── vec2 v1.0.0 (3f9c2ab81d04) github:joeCavZero/vec2
├── physics main (b77e01c95a2f) https://gitlab.com/ana/physics.git
│   └── vec2 v2.0.0 (91aa03e7c5d2) github:joeCavZero/vec2
├── util path ../util
└── shapes path libs/shapes.axol (0.1.0)
    └── lines (0.3.0)
```

In place of the commit, `(not installed)` asks for an `axol install`. At the
end of a line, `(not found)` is a `path` without a library, and `(cycle)` a
library that is already open above, so it is not shown again. A
[closed library](#closed-libraries) shows the version it was built from, and so do the
ones inside it.

### Two versions at once

Two libraries can use different versions of a third one: each version is a
separate package. Dependencies that lead to the same repository and commit
share one. `axol install`, `axol add` and `axol update` warn about it:

```text
warning: github:joecavzero/vec2 is used in 2 versions: v1.0.0 (by game), v2.0.0 (by physics). Their types are different types and their globals are not shared.
```

So a `Vec2` made by one is not a `Vec2` for the other. When that matters, use
the same version everywhere.

The same goes for a library that comes from two places, such as a `.axol` and git, or
your `[dependencies]` and the inside of a `.axol`: they are two libraries, even if the
version is the same. Each has its own globals, and the types of one are not the types
of the other. There is no warning about these.

## Import rules

Every file belongs to one project, its *package*, and its imports are resolved
there:

| Path      | In a file of the project        | In a file of a library          |
|-----------|---------------------------------|---------------------------------|
| `"io"`    | the std module                  | the std module                  |
| `"/x"`    | `x`, from the project's root    | `x`, from the library's root    |
| `"@name"` | the project's dependency `name` | the library's dependency `name` |

- **Dependencies are not shared.** If `game` uses `physics` and `physics` uses
  `vec2`, `game` can only import `"@vec2"` by listing it too.
- **A library is imported whole.** `"@vec2/format"` fails with
  `a library is imported whole: write "@vec2"`.
- **The same folder, or `.axol`, is the same library.** Reached by different names,
  paths or symbolic links, it is loaded once and everyone shares its globals.
- **Libraries can import each other.** As with files, the inner import gets
  the module as it is while its initializers still run.
- **`"/x"` stays in its project.** It can't lead, through a symbolic link, to
  a file outside the folder of the `axol.toml`, nor to a file of another
  project kept inside that folder: list that one as a dependency.
- **Single files have no libraries.** With `axol run file.fire`, `"@name"`
  fails with `local imports need a project: create one with axol new`.

A dependency is only looked for when it is imported. These errors come after
`import("@name") failed: `:

| Error                                                          | What to do                                  |
|----------------------------------------------------------------|---------------------------------------------|
| `library 'name' is not in the [dependencies] of '...'`         | add it to that `axol.toml`                  |
| `library 'name' is not installed: run 'axol install'`          | run `axol install`                          |
| `library 'name' not found: no axol.toml in '...'`              | fix its `path`                              |
| `library 'name' not found: failed to open '...'`               | the `.axol` is not there: fix its `path`    |
| `... is damaged (...)`                                         | get the `.axol` again                       |
| `... is a program, not a library`                              | its author must use `axol build --lib`      |
| `... was made by Axol ..., which can't use it`                 | ask its author for a new `.axol`            |
| `library 'name' exports nothing: no mod.fire in '...'`         | create that `mod.fire` in the library       |
