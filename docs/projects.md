# Projects

Axol runs a project, or a single file that only imports the std. Either way
the entry file only holds declarations: Axol runs its top-level
initializers, then calls its `func main`.

## Creating and running

```text
axol new hello        # creates hello/axol.toml and hello/src/main.fire
cd hello
axol run              # prints Hello, world!
axol run -- a b       # passes a, b to the program: os:args() is ["a", "b"]
```

`axol run` with no file looks for `axol.toml` in the current folder, then in
each folder above it, and runs the first project it finds. It works from
any folder inside the project. Without a project it fails:

```text
axol run: no axol.toml found in '/home/me' or any folder above it: create a project with 'axol new <name>' or run a file with 'axol run <file.fire>'
```

`axol run prog.fire [args...]` runs one file. That file can import the std
(`import("io")`), but a local import fails with
`local imports need a project: create one with axol new`.

A project can also be a library that others import: see
[libraries.md](libraries.md).

`axol build` makes one file from the whole project, `hello.axol`, that
`axol run hello.axol` runs without the source code. From a library it makes one that
other projects can use: see [build.md](build.md).

## Checking without running

`axol check` looks for errors without running anything: no initializer, no
`main`, no network.

```text
axol check            # the project around the current folder: checked 7 files
axol check prog.fire  # a single file
```

In a project it checks every `.fire` file in the entry file's folder and in
`tests/`, next to `axol.toml`, even the ones nothing imports. It skips folders
whose name starts with `.` and folders with an `axol.toml` of their own. The
code of the libraries is not checked. A library without a `main.fire` can be
checked too.

It shows the errors of all the files together, on stderr, and exits with code
1. It finds:

- syntax errors, names that do not exist and assignments to a `const`;
- `import("...")` of a file, a std module or a library that is not there, or
  that the file can't import;
- an entry file without `func main` (a single file needs one too).

**It is not a guarantee that the program works.** Some errors only show up
when the code runs, so `axol check` does not see them:

- wrong types, such as `1 + "a"`;
- calls with the wrong number of arguments;
- a field or method that a value does not have, such as `x.nme`;
- imports with a computed path, such as `import("/" .. name)`.

### Warnings

After the errors, it shows what is probably a mistake but does not keep the code
from running. Warnings do not change the exit code.

```text
warning: 'io' has no 'prinln'; did you mean 'println'?
 --> src/main.fire:4:8
  |
4 |     io:prinln(1);
  |        ^
```

- **A member that a module does not have**, for a module of the std, a file of the
  project, a library or a `mod`. If it is there but starts with `_`, the warning is
  `'_x' is private to its file`.
- **An import that nothing uses.** An import at the top of a module is exported, so
  it only counts where nothing outside can see it: in the entry file, in `tests/`,
  in a file on its own, or if its name starts with `_`.
- **A `var`, `const`, `as` or `func` inside a function that nothing uses.** One that
  only gets values is not used. Parameters and the variables of a `for each` never
  count. Start the name with `_` to say that it is on purpose.

There is a warning only when it is certain. For example, there is none for a
member of a file that has a syntax error, for a module that gets new members with
`m:name = value`, nor right after `try`.

An import right after `try`, as in `try import("@extra") else nil`, is not
checked either: the program is ready for it to fail.

Editors can show the same errors as you type, and the documentation of each
name: see [editor.md](editor.md) and [comments.md](comments.md).

## Tests

`axol test` runs the tests in `tests/`, next to `axol.toml`: see
[testing.md](testing.md). `axol run` ignores that folder.

## main.fire and mod.fire

Two file names have a role in a project:

- **`main.fire` is where the program starts.** `axol run` loads it and calls
  its `func main`. There is one per project (the `entry` of `axol.toml`), and
  no file can import it.
- **`mod.fire` is what a folder exports.** Importing a folder loads its
  `mod.fire`. It needs no `func main`, and `axol run` never starts from it.

The entry's folder can hold both. Its `mod.fire` is optional and is the
project seen as a library: what `import("/")` loads.

| In `src/`                  | `axol run`                        | `import("/")`    |
|----------------------------|-----------------------------------|------------------|
| only `main.fire`           | runs it                           | error            |
| only `mod.fire`            | error: the project is a library   | loads `mod.fire` |
| `main.fire` and `mod.fire` | runs `main.fire`                  | loads `mod.fire` |
| neither                    | error: entry file not found       | error            |

Running a library fails with
`this project is a library: nothing to run (missing src/main.fire)`.

## axol.toml

```toml
# comments start with '#'
name = "hello"
version = "0.1.0"
entry = "src/main.fire"
```

| Field     | Required | Meaning                                                           |
|-----------|----------|-------------------------------------------------------------------|
| `name`    | yes      | the project's name                                                |
| `version` | yes      | the project's version                                             |
| `entry`   | no       | the entry file, relative to `axol.toml`; default `src/main.fire`  |
| `out`     | no       | the folder where [`axol build`](build.md#where-the-file-goes) puts its file, relative to `axol.toml` and inside the project; default: next to it. Axol 0.1.1 and older refuse it |

After these fields, an optional `[dependencies]` section lists the
[libraries](libraries.md#using-a-library) the project uses. There are no
other sections.

Values are double-quoted strings, where `\"` and `\\` are the only escapes.
An unknown field, a field set twice or a missing `name` or `version` is an
error.

The program starts at the `entry` file, which must declare `func main`. Its
folder is the project root of `/...` imports. The `entry`:

- must end in `.fire` and can't be a `mod.fire`;
- must stay inside the project: no absolute path, no `..`, and no symbolic
  link to a file outside;
- must be a file, not a folder. Older projects had `entry = "src"`, with the
  program in `src/mod.fire`: rename that file to `src/main.fire` and set
  `entry = "src/main.fire"` (or remove the line).

## Modules are folders

A folder becomes a module through its `mod.fire`: importing the folder loads
that file. Other `.fire` files in a folder are private to it: only files of
the same folder can import them, usually its `mod.fire`. Apart from
the entry file, a `.fire` file that nothing imports is not part of the program.

```text
shapes/
├── axol.toml
└── src/
    ├── main.fire           entry: import("/geometry"), import("/report")
    ├── report.fire         only src/ files can import it
    ├── util/
    │   └── mod.fire        import("/util") from anywhere
    └── geometry/
        ├── mod.fire        import("/geometry") from anywhere
        ├── square.fire     only geometry/ files can import it
        └── rectangle.fire
```

[`examples/project`](../examples/project) is this layout.

## Import paths

| Path        | What it loads                                                       |
|-------------|---------------------------------------------------------------------|
| `"io"`      | the std module `io` (no slash: always the std)                      |
| `"/x"`      | `x.fire` or `x/mod.fire`, in the entry file's folder                |
| `"/a/b"`    | `a/b.fire` or `a/b/mod.fire`, below the entry file's folder         |
| `"/"`       | the `mod.fire` of the entry file's folder, if it has one            |
| `"@name"`   | the [library](libraries.md) `name` of `[dependencies]`              |

A project file has one path, the same from every file: it always starts at
the project root, even between files of the same folder.
`geometry/mod.fire` imports its `square.fire` with
`import("/geometry/square")`.

Paths are checked before anything is loaded:

- They never end in `.fire`: `import("/x.fire")` fails with
  `import paths never end in .fire: write "/x"`.
- There are no relative paths. `"./x"` fails with `'./' is not allowed in
  import paths: import from the project root with '/...'`, and `..` fails the
  same way.
- A local path starts with `/`: `"a/b"` is an error.
- The entry file can't be imported, by any path or file: `"/main"` fails
  with `the entry file can't be imported`. Move what others need to another
  file.
- `"/"` without a `mod.fire` in the entry's folder fails with
  `the project exports nothing: no mod.fire in '...'`.
- If both `x.fire` and `x/mod.fire` exist, `"/x"` is ambiguous and fails.
- A file that is not a `mod.fire` (`"/a/x"` resolving to `a/x.fire`) can only
  be imported from its own folder. From elsewhere it fails with
  `x.fire is private to its folder '...'`: import the folder instead.
  Only the project's [tests](testing.md#imports) can import it from elsewhere.
  An `import` inside a function counts as coming from the file it is written
  in, whichever file calls the function.

Each file is loaded once: a second import of it, from anywhere, gets the
same module. A cycle (`a` imports `b`, which imports `a`) does not loop:
the inner import gets the module as it is while its initializers still run.

## Visibility

A module exports every name declared at the top of its file, except those
starting with `_` (`__` included). There is no keyword for it:

```fire
import("io") as io;          // exported: other files can use m:io
import("math") as _math;     // private

const _limit = 10;           // private
const size = 3;              // exported

func _check(n) { return n < _limit; }   // private
func grow(n) { return n * size; }       // exported
```

A private name is simply not in the module: `m:_limit` fails with
`attribute not found: '_limit'`, exactly like a name that does not exist.

### Assigning to a member

A program can read the members of a module it imported and change what they
hold, but it can't assign to them, even to a `var`. Only the module's own
functions change its globals:

```fire
// lib.fire
var counter = 0;
var list = [];
func bump() { counter++; }

// main.fire
lib:bump();
lib:counter;            // 1: always the current value
lib:list.push(1);       // fine: the vector changes, unless it is frozen
lib:counter = 50;       // error, and so are += and ++
```

### Special methods

Special methods such as `__new` and `__string` live inside a `type`, not at
the top of the file, so this rule does not touch them: an exported type keeps
all its methods.

### Re-exports

A folder's `mod.fire` decides what the folder exports. To expose something
from a private file, import the file under a `_` name and bind the members
you want:

```fire
// geometry/mod.fire
import("/geometry/square") as _square;

_square:area as square_area;   // geometry:square_area is square.fire's area
```
