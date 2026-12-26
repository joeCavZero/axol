# One file with the whole program

`axol build` makes one file, a `.axol`, from a [project](projects.md):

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

Only programs can be built. A [library](libraries.md), a project without an entry
file, is an error, and a `.axol` can't be used in `[dependencies]`.

> **It hides the code, it does not lock it.** The source code is not in the file,
> but much of it can be rebuilt from what is. Strings, the names of functions,
> fields and files, and the files themselves can be read by anyone. Never put
> passwords or keys in a program.

## What goes in it

`axol build` first does what [`axol check`](projects.md#checking-without-running)
does. It shows the warnings, and with an error it stops and writes nothing. Then it
compiles:

- the entry file and every `.fire` file in its folder, even those that nothing
  imports, since `import("/" .. name)` only decides when it runs;
- every library of `[dependencies]`, and the ones they use, without their entry
  files. One that is not installed, or has an error in its code, stops the build.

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

## The files of the program

Find them with [`package:path`](std/package.md):

```fire
const icon = fs:read_bytes(package:path("assets/icon.png"));
```

A relative path in `fs`, such as `fs:read("assets/icon.png")`, starts at the folder of
whoever runs the program. It may work in your project and fail everywhere else.

In a `.axol`, the first `package:path` of the project, or of a library, extracts all
its files to a new temporary folder, which only your user can open. A program that
never calls it extracts nothing.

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

A file that was cut or changed is an error: `'game.axol' is damaged`. This finds
accidents, not a change made on purpose: run only the programs you trust.

`axol check game.axol` is an error, since there is no source code to check.

## In the repository

```text
*.axol
.axol/
```

In a `.gitignore`, `*.axol` are the files that `axol build` makes, and `.axol/` is
the folder of the [installed libraries](libraries.md#git-libraries).
