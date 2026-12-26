# Testing

`axol test` runs the tests of a project. They live in `tests/`, next to
`axol.toml`, in any subfolder:

```text
shapes/
├── axol.toml
├── src/
│   ├── main.fire
│   └── geometry/
│       ├── mod.fire
│       └── square.fire
└── tests/
    └── geometry.fire
```

## Writing a test

A test is a `func` at the top of a file, with a name that starts with `test_`
and no parameters. It passes if it returns, whatever the value, and fails if
an error leaves it. Use [`throw`](std/README.md#failing-with-throw) to fail it yourself:

```fire
// tests/geometry.fire
import("/geometry") as geometry;

func expect(value, expected) {          // not a test: a helper
    if value != expected {
        throw("expected " .. (expected as string));
    }
}

func test_square() {
    expect(geometry:square_area(3), 9);
}

func test_rectangle() {
    expect(geometry:rectangle_area(2, 5), 6);
}
```

A `test_` function with parameters is an error, and so are two with the same
name in a file.

## Running

```text
axol test               # every test
axol test square        # the ones with "square" in file::function
axol test --exact tests/geometry.fire::test_square   # only this one
axol test --exact tests/geometry.fire                # the ones of this file
```

```text
ok    tests/geometry.fire::test_square
FAIL  tests/geometry.fire::test_rectangle
error: expected 6
 --> tests/geometry.fire:6:9
  ...

1 passed, 1 failed
```

Files run in order of path, and the tests of a file in the order they are
written. Results, errors and what the tests print all go to stdout.

The exit code is 1 if anything failed. Without tests, or if the name matches
none, it prints `no tests found` and the exit code is 0. With `--exact`, a name that
does not exist is an error.

A file that does not compile counts as one failure, and the other files still
run. If it has a syntax error, it fails even when you ask for other tests by
name: Axol can't tell which tests it has. `--exact` does not read the other files.

In VS Code, [buttons over the tests](editor.md#run-and-test) run them.

## Each test starts over

Each test loads its file again, with the modules it imports, and runs their
initializers. A global that one test changes is back to its first value in the
next.

What is outside the program is shared: files on disk, environment variables,
and files or sockets a test leaves open. Paths are relative to the folder where
you run `axol test`.

`process:exit` fails with `process:exit() can't be called in a test`, because
it would end the other tests too.

## Imports

Import paths work as in the rest of the project: `"/x"` starts at the folder of
the entry file (`src/`), not at `tests/`, and `"/"` loads the `mod.fire` of a
library.

There is one difference: a file in `tests/` can also import the private files
of any folder, to test them.

```fire
import("/geometry/square") as square;   // private to src/geometry/
```

This is only for the project's own files. Two rules do not change: names that
start with `_` are not visible, and the entry file can't be imported. Move what
you want to test out of `main.fire`.

[`axol check`](projects.md#checking-without-running) follows the same rules, and
checks `tests/` too.

## Libraries

Run `axol test` in the library's folder; it needs no `main.fire`. Its tests
never run in the projects that use it.

[`examples/project`](../examples/project) and
[`examples/libraries/vec2`](../examples/libraries/vec2) have tests.
