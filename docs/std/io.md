# `io`

```fire
import("io") as io;
```

The program's standard input, output and error. Files are in [`fs`](fs.md).

```fire
func main() {
    io:print("name? ");

    const name = io:read_line();

    if name == nil {
        io:eprintln("no name");
    } else {
        io:println("hello,", name);
    }
}
```

## Output

| Function               | What it does                                                    |
|------------------------|-----------------------------------------------------------------|
| `print(values...)`     | writes the values to the standard output                        |
| `println(values...)`   | the same, and ends the line                                     |
| `eprint(values...)`    | `print`, to the standard error                                  |
| `eprintln(values...)`  | `println`, to the standard error                                |
| `flush()`              | sends to the system what is still waiting in the standard output |
| `clear_screen()`       | clears the terminal and puts the cursor at its top              |

All of them return `nil`.

- The values can be of any type and any number, even none: `io:println()` writes an
  empty line. There is one space between them.
- Each call writes everything at once and sends it to the system, so text without
  a line ending shows up right away, and `flush` is rarely needed.
- `clear_screen` writes the ANSI codes for it (`ESC[2J ESC[1;1H`), even when the
  output is a file.
- Output that cannot be written, such as to a closed pipe, is an error.

### How a value is written

[`strings:from(value)`](strings.md) gives the same text as a string.

| Value               | Text                                                            |
|---------------------|-----------------------------------------------------------------|
| a string            | as it is; inside a vec, map or object, in quotes: `["a", "b"]`  |
| a number            | its digits, without a suffix: `2u` is `2`, and `1.0` is `1`     |
| a `vec`             | `[1, 2]`                                                        |
| a `map`             | `{"a" = 1, "b" = 2}`, in the order the keys were added          |
| an object           | what its [`__string`](../constructors.md) returns, or `object {x = 1}` with its fields by name, without methods |
| a [collection](collections.md) or a [channel](channels.md) | its type and what is in it: `collections:Deque [1, 2]` |
| a module            | `module {...}`, with its members by name                        |
| a type, a function  | `<type>`, `<function>`                                          |

A value that contains itself is written `<cycle>` where it repeats. What is inside
more than 100 vectors, maps, objects or modules is written `...`.

## Input

| Function       | Result                                                                  |
|----------------|-------------------------------------------------------------------------|
| `read_line()`  | the next line without its `\n` or `\r\n`, or `nil` at the end           |
| `read_all()`   | all that is left, as a string; `""` at the end                          |
| `read_byte()`  | the next `byte`, or `nil` at the end                                    |

- An empty line is `""`, not `nil`, so a loop until `nil` reads all the lines.
- `read_line` and `read_all` fail if the text is not UTF-8. `read_byte` takes
  any input.
- All of them can be mixed: each one goes on from where the last one stopped.
- They wait for the input, and meanwhile **no** other thread of the program runs:
  see [Blocking and green threads](README.md#blocking-and-green-threads).

```fire
var line = io:read_line();

while line != nil {
    io:println(line.len(), line);
    line = io:read_line();
}
```

## Terminal

`is_terminal(stream)` says whether `"stdin"`, `"stdout"` or `"stderr"` is a terminal,
a `bool`. It is `false` for a file or for another program, as in `axol run a.fire |
less`. Any other `stream` is an error.

```fire
if io:is_terminal("stdout") { io:clear_screen(); }
```
