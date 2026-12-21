# Projects

Axol runs a project, or a single file that only imports the std. Either way
the entry file only holds declarations: Axol runs its top-level
initializers, then calls its `func main`.

## Creating and running

```text
axol new hello        # creates hello/axol.toml and hello/src/mod.fire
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

## axol.toml

```toml
# comments start with '#'
name = "hello"
version = "0.1.0"
entry = "src"
```

| Field     | Required | Meaning                                                  |
|-----------|----------|----------------------------------------------------------|
| `name`    | yes      | the project's name                                       |
| `version` | yes      | the project's version                                    |
| `entry`   | no       | the entry folder, relative to `axol.toml`; default `src` |

Values are double-quoted strings, where `\"` and `\\` are the only escapes.
An unknown field, a field set twice or a missing `name` or `version` is an
error. `entry` must stay inside the project: no absolute path and no `..`.

The program starts at `<entry>/mod.fire`, which must declare `func main`.

## Modules are folders

A folder becomes a module through its `mod.fire`: importing the folder loads
that file. Other `.fire` files in a folder are private to it: only files of
the same folder can import them, usually its `mod.fire`. A `.fire` file that
no module imports is not part of the program.

```text
shapes/
├── axol.toml
└── src/
    ├── mod.fire            entry: import("./geometry"), import("./report")
    ├── report.fire         only src/ files can import it
    ├── util/
    │   └── mod.fire        import("/util") from anywhere
    └── geometry/
        ├── mod.fire        import("./geometry") from src/
        ├── square.fire     only geometry/ files can import it
        └── rectangle.fire
```

[`examples/project`](../examples/project) is this layout.

## Import paths

| Path        | What it loads                                                       |
|-------------|---------------------------------------------------------------------|
| `"io"`      | the std module `io` (no slash: always the std)                      |
| `"./x"`     | `x.fire` or `x/mod.fire`, in the importing file's folder            |
| `"./a/b"`   | `a/b.fire` or `a/b/mod.fire`, below the importing file's folder     |
| `"/a/b"`    | `a/b.fire` or `a/b/mod.fire`, below the project root (entry folder) |
| `"/"`       | the entry's own `mod.fire`                                          |

Paths are checked before anything is loaded:

- They never end in `.fire`: `import("./x.fire")` fails with
  `import paths never end in .fire: write "./x"`.
- `..` is not allowed: reach other folders from the root with `/...`.
- A local path starts with `./` or `/`: `"a/b"` is an error.
- If both `x.fire` and `x/mod.fire` exist, `"./x"` is ambiguous and fails.
- A file that is not a `mod.fire` (`"./x"` resolving to `x.fire`) can only
  be imported from its own folder. From elsewhere it fails with
  `x.fire is private to its folder '...'`: import the folder instead.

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

Special methods such as `__new` and `__string` live inside a `type`, not at
the top of the file, so this rule does not touch them: an exported type keeps
all its methods.

### Re-exports

A folder's `mod.fire` decides what the folder exports. To expose something
from a private file, import the file under a `_` name and bind the members
you want:

```fire
// geometry/mod.fire
import("./square") as _square;

_square:area as square_area;   // geometry:square_area is square.fire's area
```
