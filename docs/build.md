# One file with a whole program or library

`axol build` makes one file, a `.axol`, from a [project](projects.md). A program is run
with it, and a [library](#libraries) is used by other projects:

```text
cd game
axol build                 # creates game.axol, next to axol.toml
axol run game.axol x y     # runs it, from any folder; os:args() is ["x", "y"]
```

It has the compiled program, the libraries it uses and the files of both: images,
sounds, native libraries. Whoever gets it needs Axol, but not the source code, the
libraries or `git`.

The file is called after the `name` in `axol.toml`, so that name must be one that
every system accepts for a file: no `/`, `\`, `:`, `*`, `?`, `"`, `<`, `>` or `|`.
The file also has that name and the `version`.

> **It hides the code, it does not lock it.** The source code is not in the file,
> but much of it can be rebuilt from what is. Strings, the names of functions,
> fields and files, and the files themselves can be read by anyone. Never put
> passwords or keys in a program or a library.

## Libraries

```text
cd vec2
axol build --out ../game/libs      # creates ../game/libs/vec2.axol

cd ../game
axol add --path libs/vec2.axol     # vec2 = { path = "libs/vec2.axol" }
```

The code that uses it is the same as with the folder of the library:
`import("@vec2") as vec2;`. See
[Closed libraries](libraries.md#closed-libraries) for the side of who uses it.

| The project has            | `axol build` | `axol build --lib` |
|----------------------------|--------------|--------------------|
| only `main.fire`           | a program    | error              |
| only `mod.fire`            | a library    | a library          |
| `main.fire` and `mod.fire` | a program    | a library, without `main.fire` |

The libraries that it uses go inside the file, so there is nothing else to install.

A library is not run, and a program is not used as a library: each is an error that
says what to do.

### What others can read in it

An editor needs the names, the parameters and the documentation of a library, so a
library has an *outline* of each of its files, **as plain text**:

| In the outline                                          | Not in the outline                |
|---------------------------------------------------------|-----------------------------------|
| the names it exports: functions, types and `mod`s with their members, `var`s and `const`s | the names at the top of a file that start with `_`, unless something exported leads to them |
| parameters and types, also the types that Axol [inferred](editor.md#types-that-are-not-written) | the code inside functions |
| the imports, with the names that start with `_` too      | values that are not a simple literal |
| the documentation of all that, `///` and `//!`          | the other comments                |

- The members of a type that is there are all there, also the ones that start with `_`.
- The code of the functions goes compiled, not as text. As the warning above says,
  that hides it but does not lock it.
- The files of the libraries inside it have their outlines too.

A program has no outlines.

### A new version of Axol may ask for a new file

A `.axol` has a format, and it is not the same forever. An Axol that has another one
can't use the file: **its author must build it again**, or whoever has the source
code. This does not happen with source code, so for a library that is open,
[git](libraries.md#git-libraries) is still better.

## Where the file goes

Next to `axol.toml`, unless you choose a folder:

```text
axol build --out dist      # creates dist/game.axol
```

`--out` starts at the current folder. To not repeat it, write it in `axol.toml`,
before `[dependencies]`:

```toml
name = "game"
version = "0.1.0"
out = "dist"
```

- This one starts at the folder of the `axol.toml`, and stays inside the project: it
  can't be absolute nor have `..`. `--out` can lead anywhere, and wins over it.
- The folder is created if it does not exist, with the ones above it.
- It is a folder, not the name of the file. A name that ends in `.axol`, or the one of
  a file that exists, is an error.
- In a library that is a dependency of another project, `out` means nothing.
- If the build fails, the folder is left as it was, with the `.axol` it had.

> **Axol 0.1.1 and older refuse an `axol.toml` with `out`**, as they do with any field
> they don't know. If you publish a library in git, `out` keeps whoever has one of them
> from using it: use `--out` instead.

## What goes in it

`axol build` first does what [`axol check`](projects.md#checking-without-running)
does. It shows the warnings, and with an error it stops and writes nothing. Then it
compiles:

- the entry file, if it is a program, and every other `.fire` file in its folder, even those that nothing
  imports, since `import("/" .. name)` only decides when it runs;
- every library of `[dependencies]`, and the ones they use, without their entry
  files. One that is not installed, or has an error in its code, stops the build. One
  that is a `.axol` is already compiled: it goes as it is, with its files, and the new
  file does not need the old one.

The other files in the folder of the project, and of each library, go as they are,
except:

| Not in it | |
|-----------|---|
| names that start with `.` | `.git`, `.axol`, `.env`..., in any folder |
| `*.fire` and `*.axol` | in any folder |
| `axol.toml` and `axol.lock` | the ones of the project and of each library |
| `tests/` | the folder of the [tests](testing.md), at the top |
| folders with an `axol.toml` | they are other projects |

A symbolic link to a file goes as that file. One that leads out of the project, or
to something that is not in it, such as `.env`, is an error. A link to a folder is
not followed: there is a warning, and imports through it still work.

Comments, the path of your folder, and where the dependencies come from are not in
the file either.

**Read the list it shows**, to see if something private went along:

```text
created game.axol: 12 modules, 3.4 MB
these files are in it too:
    LICENSE (1.0 KB)
    assets/icon.png (12.3 KB)
    @sound/LICENSE (1.1 KB)
    @sound/native/linux-x64/libsound.so (3.3 MB)
```

Licenses go because many of them ask for it.

The same project always gives the same bytes, in the same system and with the same
Axol.

## The files of a program or library

Find them with [`package:path`](std/package.md):

```fire
const icon = fs:read_bytes(package:path("assets/icon.png"));
```

A relative path in `fs`, such as `fs:read("assets/icon.png")`, starts at the folder of
whoever runs the program. It may work in your project and fail everywhere else.

In a `.axol`, the first `package:path` of the project, or of a library, extracts all
its files to a new temporary folder, which only your user can open. What never calls
it extracts nothing. A library that is a `.axol` does the same in a project that is
not, with `axol run` and `axol test`.

**What the program writes there is gone when it ends.** Saved games, settings and
anything else to keep must go to another folder.

The temporary folder is deleted when the program ends, with an error or not.
`process:exit`, Ctrl+C and a crash leave it there, and so does, on Windows, a native
library that the program did not [close](std/ffi.md#libraries). The next `.axol` that
extracts its files deletes it.

## Other systems

The same `.axol` runs in every system that has Axol. If it uses native libraries with
[`ffi`](std/ffi.md), the project needs the one of each system: see
[Files that come with a library](libraries.md#files-that-come-with-a-library).

A file that can be executed keeps that permission if the `.axol` was built on Linux
or macOS. Windows does not have it, so build there only if no such file is needed on
other systems.

## Errors

They say the same as in the project, with the file, the line and the functions, but
can't show the line of code. A file of a library starts with `@` and its name:

```text
error: index out of bounds
 --> @vec2/src/mod.fire:6:12
  = index 5, length 1
  |
  = stack trace:
      in get at @vec2/src/mod.fire:6:12
      in main at src/main.fire:11:25
```

If two libraries have the same name, the second is `@vec2-2`.

In a project that uses a library that is a `.axol`, the files of the library start with
the path of that file, `libs/vec2.axol/src/mod.fire:6:12`, and only the files of the
project show the line of code.

A file that was cut or changed is an error: `'game.axol' is damaged`. This finds
accidents, not a change made on purpose: run only the programs, and use only the
libraries, that you trust.

`axol check game.axol` is an error, since there is no source code to check.

## In the repository

```text
*.axol
.axol/
```

In a `.gitignore`, `*.axol` are the files that `axol build` makes, and `.axol/` is
the folder of the [installed libraries](libraries.md#git-libraries).

**`*.axol` also hides the libraries that the project uses**, and without them whoever
clones it can't run it. To keep the ones in `libs/`, add a line after it:

```text
*.axol
!libs/*.axol
.axol/
```
