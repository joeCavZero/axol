# `process`

```fire
import("process") as process;
```

## This process

| Function      | Result                                                     |
|---------------|------------------------------------------------------------|
| `pid()`       | the process id, `int`                                      |
| `exit(code)`  | flushes stdout and stderr and ends the process with `code`, an `int` that must fit in 32 bits. An error in a [test](../testing.md) |

## Running programs

There is **no implicit shell**: the command and its arguments go to the
program exactly as given. To use a shell, run it yourself:

```fire
process:run("sh", ["-c", "ls | wc -l"]);
```

### `run(cmd, args, options?)`

Runs the program to the end and returns a `process:Output`:

| Field     | Value                                                    |
|-----------|----------------------------------------------------------|
| `code`    | exit code, `int`, or `nil` if a signal killed it         |
| `success` | `bool`, `true` when the code is 0                        |
| `stdout`  | everything it wrote to stdout, `string`                  |
| `stderr`  | everything it wrote to stderr, `string`                  |

Output is decoded as UTF-8; invalid bytes become U+FFFD.

A non-zero exit code is **not** an error: check `code` or `success`. A
program that cannot start is: `process:run() failed to start 'x': No such
file or directory (os error 2)`.

Options (a map):

| Key           | Value                                                           |
|---------------|-----------------------------------------------------------------|
| `"cwd"`       | directory to run in                                             |
| `"env"`       | map of string to string, added to the environment               |
| `"clear_env"` | `true` to start from an empty environment                       |
| `"stdin"`     | string written to the program's input (then closed). Without it, the input is empty |

```fire
const out = process:run("sort", [], {"stdin" = "b\na\n"});
io:println(out.stdout);   // a\nb\n
```

The input is written before the output is read, so a program that writes a
lot before it has read a large input can stall. Use `spawn` for that.

### `spawn(cmd, args, options?)`

Starts the program and returns a `process:Child` right away. Options are
those of `run`, except that `"stdin"`, `"stdout"` and `"stderr"` choose
where each stream goes: `"inherit"` (this process's), `"pipe"` (read or
written through the handle) or `"null"`. By default stdin is `"null"`, and
stdout and stderr are `"pipe"`.

A piped stdout that nobody reads fills up and stalls the program until
`wait()` reads it. Use `"inherit"` or `"null"` for programs whose output
you do not need.

### `process:Child`

| Method          | Result                                                                  |
|-----------------|-------------------------------------------------------------------------|
| `pid()`         | the child's process id                                                  |
| `write(s)`      | writes `s` to its stdin (needs `"stdin" = "pipe"`)                      |
| `close_stdin()` | closes its stdin, so it sees the end of its input                       |
| `try_wait()`    | a `process:Output` if it has exited, or `nil` while it runs. Never blocks. `stdout` and `stderr` are empty: `wait()` reads them |
| `wait()`        | waits for it to exit and returns its `process:Output`, with what it wrote to piped streams. Closes stdin first and closes the handle afterwards |
| `kill()`        | kills it (no effect if it already exited); then call `wait()`           |
| `close()`       | releases the handle without waiting: the program keeps running          |

```fire
const cat = process:spawn("cat", [], {"stdin" = "pipe"});
cat.write("hello\n");
io:println(cat.wait().stdout);   // hello
```

## Waiting and green threads

`run` and `wait` block every Fire thread until the program exits. To keep
other threads running, poll:

```fire
const child = process:spawn("sleep", ["1"], {"stdout" = "null"});

while child.try_wait() == nil {
    threads:yield();
}
```
