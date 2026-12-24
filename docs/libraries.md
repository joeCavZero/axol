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
axol remove vec2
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
| `path`    | the library's folder, relative to the folder of this `axol.toml`; it can't be combined with other fields |
| `git`     | the repository: `github:owner/repo`, `https://...` or `ssh://...`        |
| `version` | with `git`: the exact name of a tag                                      |
| `branch`  | with `git`: the name of a branch                                         |
| `commit`  | with `git`: the 40 hexadecimal digits of a commit                        |

`git` needs exactly one of `version`, `branch` and `commit`. Its address
can't hold a password or token; `ssh://git@host/...` is fine.

A `path` library is used where it is: nothing is copied, and its changes show
up in the next run.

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
tag is moved, so everyone working on the project gets the same files. To
follow a branch again, delete its line and run `axol install`.

| File        | In your repository?                                                    |
|-------------|------------------------------------------------------------------------|
| `axol.toml` | yes                                                                    |
| `axol.lock` | yes: whoever clones the project runs `axol install` and gets the same commits |
| `.axol/`    | no: it has its own `.gitignore`, and `axol install` creates it again   |

Only the `axol.lock` and `.axol/` of the project being run count: those of a
library are ignored.

A downloaded library is checked before it is installed, and none of its code
runs. It must have a valid `axol.toml` and a `mod.fire`, no symbolic link that
is broken or leads out of it, and no `path` dependencies. Git submodules are
not downloaded.

Two versions of a library can be used at once, for example by two other
libraries: each one is a separate package. Dependencies that lead to the same
repository and commit share one.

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
- **The same folder is the same library.** Reached by different names, paths
  or symbolic links, it is loaded once and everyone shares its globals.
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
| `library 'name' exports nothing: no mod.fire in '...'`         | create that `mod.fire` in the library       |
