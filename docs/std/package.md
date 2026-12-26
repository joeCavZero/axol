# `package`

```fire
import("package") as package;
```

Finds the files that come with a package: a [project](../projects.md) or a
[library](../libraries.md).

| Name         | Result                                                                   |
|--------------|--------------------------------------------------------------------------|
| `path(path)` | the absolute path of `path`, which starts at the folder of the `axol.toml` |

```fire
const icon = fs:read_bytes(package:path("assets/icon.png"));
const lib = ffi:open(package:path("native/linux-x64/libsound.so"));
```

A relative path given to `fs` or to `ffi:open` starts at the current directory,
which is the one of whoever runs the program. `package:path` does not depend on
it.

## Whose package

The package is the one of the file that wrote the `import`. So a library finds
its own files, also when the project calls one of its functions much later, and
the project and each library it uses have a different `package:path`.

It starts at the folder of the `axol.toml`, and not at the root of imports: the
file `src/data.txt` is `package:path("src/data.txt")`. The files in `tests/` are of
the project too.

## Paths

- `path` has `/` in every system, and the result has the separator of the system.
- It does not look at the disk: the file does not have to exist.
- An empty path, an absolute one (on Windows also `C:\...` and `\...`) and one with
  `..` are errors.
- `"."` is the folder itself.

## In a `.axol`

In a program or library made by [`axol build`](../build.md), the first call extracts the
files of the package to a temporary folder, and the paths start there. In a project that
uses such a library, only the files of the library are extracted. The folder is deleted
when the program ends, with everything the program wrote in it, or
[a little later](../build.md#the-files-of-a-program-or-library). The code and `tests/` are not
there.

## Without a project

In a file run without a project (`axol run file.fire`) the import works, but
there is no package:

```text
package:path() needs a project: create one with axol new
```
