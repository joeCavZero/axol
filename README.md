<div align="center">
  <img src="docs/assets/axol-logo.png" width="400" />
</div>

<h1 align="center">AXOL</h1>

<p align="center">
An ecosystem for the Fire programming language.
</p>

<p align="center">
Fast - Simple - Modular - Portable
</p>

<p align="center">
  <a href="https://github.com/joeCavZero/axol/actions/workflows/tests.yml"><img src="https://github.com/joeCavZero/axol/actions/workflows/tests.yml/badge.svg?branch=dev" alt="Tests" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT" /></a>
</p>

---

## About

Axol runs programs written in Fire. [Fire](https://github.com/joeCavZero/fire)
is the language. Axol is a single program, `axol`, with the standard library,
projects, libraries, tests and editor support.

## Features

- A standard library of 17 modules.
- Projects, split into files and modules.
- Libraries from git, with their exact commits kept in `axol.lock`.
- `axol check` finds errors without running the program.
- `axol test` runs the tests of a project.
- `axol build` puts a whole program or library in one file, without its source code.
- A language server for editors.
- Green threads, and channels to pass values between them.
- Operators and special methods on your own types.
- Calls to C functions with `ffi`.
- Errors that show the line of code and the call stack.

## Install

The programs, ready to use, are in the
[latest release](https://github.com/joeCavZero/axol/releases/latest). You only need
`git` to use libraries from git.

| File | System |
|------|--------|
| `axol-linux-x64.tar.gz` | Linux x64, with glibc 2.35 or newer, as in Ubuntu 22.04 |
| `axol-windows-x64.zip` | Windows x64 |
| `axol-macos-arm64.tar.gz` | Mac with Apple Silicon |
| `axol-macos-x64.tar.gz` | Mac with Intel |

On Linux and macOS, change the name of the file to the one of your system:

```sh
sudo mkdir -p /usr/local/bin
curl -fL https://github.com/joeCavZero/axol/releases/latest/download/axol-linux-x64.tar.gz | sudo tar -xzo -C /usr/local/bin axol
```

On Windows, in PowerShell. Open another terminal afterwards:

```powershell
$dir = "$env:LOCALAPPDATA\Programs\axol"
New-Item -ItemType Directory -Force $dir | Out-Null
curl.exe -fL https://github.com/joeCavZero/axol/releases/latest/download/axol-windows-x64.zip -o "$env:TEMP\axol.zip"
Expand-Archive -Force "$env:TEMP\axol.zip" $dir
$path = [Environment]::GetEnvironmentVariable("Path", "User")
if (";$path;" -notlike "*;$dir;*") { [Environment]::SetEnvironmentVariable("Path", "$dir;$path", "User") }
```

> **The programs are not signed.** On macOS, download them with the `curl` above:
> the system blocks what was downloaded by the browser. On Windows, SmartScreen may
> show a warning.

Check that it works:

```sh
axol version
```

On other systems, build it, with Rust 1.89 or newer:

```sh
cargo install --locked --git https://github.com/joeCavZero/axol --branch stable
```

## Getting started

```sh
axol new hello
cd hello
axol run
```

`axol new` creates `axol.toml` and this `src/main.fire`:

```fire
import("io") as io;

func main() {
    io:println("Hello, world!");
}
```

`axol run` prints:

```text
Hello, world!
```

A file can also run on its own, without a project:

```sh
axol run file.fire
```

## A taste of the language

This is [examples/tour.fire](examples/tour.fire):

```fire
import("io") as io;
import("collections") as collections;
import("threads") as threads;

type Point {
    var x: int;
    var y: int;

    func __new(x: int, y: int) { return Point:{x = x, y = y}; }
    func __add(self, other) { return Point(self.x + other.x, self.y + other.y); }
    func __string(self) { return "(" .. (self.x as string) .. ", " .. (self.y as string) .. ")"; }
}

func check_age(age: int) -> int {
    if age < 0 { throw("negative age"); }
    return age;
}

func double(n: int) -> int { return n * 2; }

func main() {
    io:println(Point(1, 2) + Point(3, 4));              // (4, 6)

    io:println([1, 2, 3].maps(double));                 // [2, 4, 6]
    io:println(collections:set([1, 2, 2]).len());       // 2

    const age = try check_age(-1) else 0;               // the error becomes 0
    io:println(age);                                    // 0

    const work = threads:spawn(double, 21);             // a green thread
    io:println(work.join());                            // 42
}
```

Run it, from the folder of this repository, with:

```sh
axol run examples/tour.fire
```

## Commands

| Command | What it does |
|---------|--------------|
| `axol new <name>` | creates a project |
| `axol new --lib <name>` | creates a library |
| `axol run` | runs the project of the current folder |
| `axol run -- [args...]` | runs the project with arguments |
| `axol run <file.fire> [args...]` | runs a single file, which can only import the standard library |
| `axol run <file.axol> [args...]` | runs a program made by `axol build` |
| `axol build` | makes `<name>.axol`, one file with the compiled project, its libraries and their files. Without an entry file, it is a library: see [docs/build.md](docs/build.md) |
| `axol build --lib` | makes a library, even if the project has an entry file |
| `axol build --out <folder>` | puts the file in that folder |
| `axol check` | checks every file of the project without running anything |
| `axol check <file.fire>` | checks a single file |
| `axol test` | runs the tests of the project |
| `axol test <name>` | runs only the tests with `<name>` in `file::function` |
| `axol test --exact <file>::<function>` | runs only that test |
| `axol install` | installs the libraries of the project, at the commits of `axol.lock` |
| `axol add --git <url>` | adds a library from a git repository; `--version`, `--branch` or `--commit` chooses which one |
| `axol add --path <folder>` | adds a library from a folder |
| `axol add --path <file.axol>` | adds a library made by `axol build` |
| `axol add ... --as <name>` | chooses the name the library is imported with |
| `axol remove <name>` | removes a library from the project |
| `axol update [name]` | moves the libraries that follow a branch to its newest commit, and tells about new versions |
| `axol libs` | shows the libraries as a tree |
| `axol lsp` | starts the language server, for editors |
| `axol version` | shows the version of Axol |
| `axol help` | shows the help |

## Standard library

| Module | What it does |
|--------|--------------|
| [`io`](docs/std/io.md) | standard input and output |
| [`threads`](docs/std/threads.md) | green threads |
| [`math`](docs/std/math.md) | math functions and constants |
| [`strings`](docs/std/strings.md) | text from any value, from bytes and from a code point |
| [`collections`](docs/std/collections.md) | `Set`, `Deque`, `PriorityQueue` and `SortedMap` |
| [`channels`](docs/std/channels.md) | passing values between threads |
| [`bytes`](docs/std/bytes.md) | numbers as bytes and back, and hexadecimal |
| [`bits`](docs/std/bits.md) | operations on the bits of an integer |
| [`random`](docs/std/random.md) | pseudo-random numbers with a seed, not for cryptography |
| [`time`](docs/std/time.md) | clock, UTC dates, formatting and ISO 8601 |
| [`os`](docs/std/os.md) | platform, environment, current directory and program arguments |
| [`process`](docs/std/process.md) | process id, exit, and running other programs |
| [`path`](docs/std/path.md) | joining and splitting paths |
| [`package`](docs/std/package.md) | the files that come with a project or a library |
| [`fs`](docs/std/fs.md) | files and directories |
| [`net`](docs/std/net.md) | addresses, TCP and UDP |
| [`ffi`](docs/std/ffi.md) | calling C functions in dynamic libraries, which is unsafe by nature |

Strings, vectors, maps and other built-in values also have
[methods](docs/methods.md), which need no import.

## Libraries

Create a library:

```sh
axol new --lib vec2
```

Add one to your project, from GitHub:

```sh
axol add --git github:owner/repo
```

Then import it by its name:

```fire
import("@name") as name;
```

> **A library can do everything your program can.** It can read and delete
> files, run commands and call native code. Only add libraries you trust.

See [docs/libraries.md](docs/libraries.md).

## Editor support

`axol lsp` is a language server. While you type, it shows errors and
documentation, goes to where a name was declared, lists what a file declares,
completes names and shows the parameters of a call. It also finds and renames a
name in the whole project, fixes some problems, and corrects the imports when a file
gets another name. In VS Code there are buttons to run the program and its tests.

[docs/editor.md](docs/editor.md) explains how to set it up in VS Code, Neovim
and Helix.

## Documentation

| File | What it explains |
|------|------------------|
| [build.md](docs/build.md) | `axol build`: a program or a library in one file, what goes in it and what others can read |
| [comments.md](docs/comments.md) | documentation comments, `///` and `//!`, which editors show |
| [constructors.md](docs/constructors.md) | `__new`, which runs when a type is called, and the other special methods |
| [editor.md](docs/editor.md) | setting up an editor, and what the language server can and cannot see |
| [libraries.md](docs/libraries.md) | creating, adding and updating libraries, and `axol.lock` |
| [methods.md](docs/methods.md) | the methods of strings, vectors, maps and other built-in values, and `freeze` |
| [operators.md](docs/operators.md) | operators and equality on your own types |
| [projects.md](docs/projects.md) | projects, `axol.toml`, `axol check`, modules, import paths and visibility |
| [testing.md](docs/testing.md) | writing and running tests |
| [std/README.md](docs/std/README.md) | the standard library and the rules all its modules follow: errors, `throw`, `is` and `impls`, handles |

The language itself is explained in the
[documentation of Fire](https://github.com/joeCavZero/fire/tree/dev/docs).

## Building and testing

```sh
cargo build --release
cargo test
```

Cargo downloads Fire by itself. The program is built in `target/release`.

The tests run on Linux, Windows and macOS on every push to the `dev` branch and
on every pull request.

### Releasing

With the tests of `dev` passing, this publishes the version of `Cargo.toml`, if it
was not published yet:

```sh
git push origin dev:stable
```

The extension with the colors comes from the `stable` branch of Fire.

`Release` can also be started by hand, in the Actions tab: it builds everything and
publishes nothing.

## License

Axol is under the [MIT License](LICENSE). The program includes the library
[`colored`](https://github.com/colored-rs/colored), which is under the MPL 2.0.
