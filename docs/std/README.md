# The Axol std

Native modules every Axol program can import by name:

```fire
import("io") as io;
import("math") as math;

func main() {
    io:println(math:sqrt(2.0));
}
```

Your own types can define [operators](../operators.md) (`a + b`).

Vectors, strings, maps and other built-in values also have
[methods](../methods.md), which need no import (`v.push(1)`, `s.split(",")`).

Every module follows the rules below. A module's own page lists its
functions.

## Modules

| Module                    | What it does                                                          |
|---------------------------|-----------------------------------------------------------------------|
| [`io`](io.md)             | standard input and output                                             |
| [`threads`](threads.md)   | green threads: `spawn`, `yield`, `sleep`, and `t.join()`              |
| [`math`](math.md)         | float functions, `abs`/`min`/`max`/`clamp`, `gcd`/`lcm`, constants    |
| [`strings`](strings.md)   | text from any value, `from(value)`, from bytes and from a code point  |
| [`collections`](collections.md) | `Set`, `Deque`, `PriorityQueue` and `SortedMap`                 |
| [`channels`](channels.md) | passing values between threads                                        |
| [`bytes`](bytes.md)       | numbers as bytes and back, and hexadecimal                            |
| [`bits`](bits.md)         | operations on the bits of an integer                                  |
| [`random`](random.md)     | seedable pseudo-random numbers (not cryptographic)                    |
| [`time`](time.md)         | clock, UTC dates, formatting and ISO 8601                             |
| [`os`](os.md)             | platform, environment, current directory, program arguments           |
| [`process`](process.md)   | pid, exit, running programs and child processes                       |
| [`path`](path.md)         | lexical path manipulation (no disk access)                            |
| [`package`](package.md)   | the files that come with a project or a library                       |
| [`fs`](fs.md)             | files, directories and the `fs:File` handle                           |
| [`net`](net.md)           | addresses, TCP and UDP, with non-blocking `try_*` variants            |
| [`ffi`](ffi.md)           | calling C functions in dynamic libraries (unsafe by nature)           |

## One thing, one place

Each feature lives in exactly one module:

| Feature                                                   | Where                 |
|-----------------------------------------------------------|-----------------------|
| environment variables, current directory, program arguments, platform  | `os`       |
| process id, exiting, running other programs               | `process`             |
| joining and splitting paths (no disk access)              | `path`                |
| finding the files that come with a package                | `package`             |
| reading and writing the disk                              | `fs`                  |
| sleeping                                                  | `threads:sleep(ms)`   |
| powers                                                    | the `**` operator     |
| working on a string, vector or map                        | its [methods](../methods.md) |
| turning a value into text                                 | `strings:from(x)` (what `io:print` writes) |
| structures of data other than `vec` and `map`             | `collections`         |
| messages between threads                                  | `channels`            |
| the bytes of a number                                     | `bytes`               |
| operations on bits                                        | `bits`                |

## `nil` means absent, an error means failed

A function returns `nil` when the thing it looks for is not there, and fails
when it could not do its job:

| `nil` (absent)                                  | error (failed)                          |
|-------------------------------------------------|-----------------------------------------|
| end of input (`io:read_line()`)                 | a file that cannot be opened            |
| `s.find(x)` with no match                       | a refused connection                    |
| `"abc".parse_int()`                             | an index out of range                   |
| an environment variable that is not set         | an argument of the wrong type           |

Where failing is common, a predicate lets you check first (`fs:exists`,
`net:is_ip`, ...). An error can also be caught at the call with Fire's `try`:
`try fs:read("a.txt") else ""`.

### Failing with `throw`

Your own functions fail with `throw(value)`, a global that needs no import.
The value is a string or a number, and it is the whole message of the error:

```fire
func check_age(age) {
    if age < 0 { throw("negative age"); }
    return age;
}

func main() {
    try check_age(-1);              // nil
    try check_age(-1) else 0;       // 0
    check_age(-1);                  // ends the program with code 1
}
```

```text
error: negative age
 --> prog.fire:2:18
```

It is an error like any other: it goes up through every call, including
constructors, methods such as `v.maps(f)` and imported modules, until a
`try` catches it. In a thread, it comes out
of [`t.join()` and `t.get()`](threads.md#when-a-thread-fails). `try ... else` does
not give the value that was thrown.

Anything else, `nil` included, is an error of `throw` itself:
`throw() expected a string or a number as argument 1, got nil`.

### Error messages

An error names the call that failed, says what failed and, when the system
was involved, ends with the system's message:

```text
fs:read() failed to read 'a.txt': No such file or directory (os error 2)
math:sqrt() expected f32 or f64 as argument 1, got int: use 'x as f64'
```

Under it, the stack trace lists the calls in progress, the innermost first. A
call that repeats (recursion) is shown once, with the count, and only the 50
innermost calls are known:

```text
error: stack overflow: too many calls are waiting to return
 --> prog.fire:1:20
  |
1 | func f(n) { return f(n + 1); }
  |                    ^
  |
  = stack trace:
      in f at prog.fire:1:20 (50 times)
```

### Recursion

A thread can have 10 thousand calls waiting to return. One more is the error
above, which a `try` catches like any other.

The limit is 100 for calls that go through Axol itself, all of them together:
`__new` in `T(...)`, `__string` when a value is printed, `__equal` in `==` and
`!=`, and the function given to a method such as `v.maps(f)`.

Printing a value with more than 100 vectors, maps, objects or modules one
inside the other writes `...` in place of what is deeper.

A method of a handle names its type: `fs:File.read_line() called on a closed file`.

### Arity

Every function checks how many arguments it got:

```text
math:hypot() expected 2 arguments, got 1
process:run() expected 2 to 3 arguments, got 1
```

So do the methods. Only the functions that take any number of values, such as
`io:println(values...)`, have no maximum.

## `is` and `impls`

Two operators, with no import, ask about the type of a value:

| Expression  | `true` when                                                              |
|-------------|--------------------------------------------------------------------------|
| `x is T`    | `x` is of the type `T`                                                   |
| `x impls T` | `x` has every member that `T` declares, even if it is of another type    |

```fire
type Person { var __type = Person; var name; }
type Named { var name; }

const p = Person:{name = "Joe"};

p is Person;               // true
p is Named;                // false: it is a Person
p impls Named;             // true: it has a `name`

1 is int;                  // true
1 is uint;                 // false: nothing is converted
1 impls [int, uint];       // true: any type of the vec will do
```

- For `is` to work with a type of yours, it must declare `var __type = T;`, as the
  types of the std do. Without it, `x is T` is always `false`.
- `__type` is a member like the others: an object without it does not `impls` a
  type that declares it.
- `impls` looks at the names of the members, not at the types they declare.
- For the types of Fire (`int`, `string`, `vec`, `func`...), both are the same.
- With **`any`** they are opposites: `x is any` is always `false`, since `any` is not
  the type of any value, and `x impls any` is always `true`, since `any` asks for
  nothing. Both hold for `nil` too.
- `is` takes one type. A vec of types is only for `impls`.

## Values

- Indexes, sizes, counts and times are `int`, like Fire's own indexing.
  When a negative value makes no sense, it is an error.
- Bytes are a `vec` of `byte`.
- Paths are `string`.
- Fire never converts implicitly, and neither does the std: a function that
  expects an `int` rejects a `uint` or an `f64`.

## Handles

An open resource (a file, a socket, a child process, a library) is an object
of a type the module exports, such as `fs:File`:

```fire
var f = fs:open("notes.txt", "read");

io:println(f is fs:File);   // true
io:println(f.read_line());

f.close();
f.close();                  // closing twice is fine
f.read_line();              // error: fs:File.read_line() called on a closed file
```

- The object carries the type in its `__type` field, so `is` works.
- Closing is explicit. A handle that is never closed stays open until the
  process ends: Fire's collector does not tell Axol when an object dies.
- The [`collections`](collections.md) and the [`channels`](channels.md) are **not**
  handles, even if they are objects of exported types too. What they hold is in
  the program's memory, so they are collected like any other value, and there is
  nothing to release: a collection has no `close()`, and the one of a channel only
  tells who receives that nothing else is coming.

## Structured data and options

- Structured results (file metadata, a date, the output of a process, a UDP
  packet) are objects of exported types too (`fs:Metadata`, `time:Date`,
  ...), so `x is time:Date` works.
- Options are passed as a map with string keys, since Fire has no anonymous
  objects:

  ```fire
  process:run("ls", [], {"cwd" = "/tmp"});
  ```

  An unknown key is an error, so a misspelled option is never ignored.

## Blocking and green threads

Fire's threads are green threads that share one OS thread. A call that
blocks (reading a large file, waiting for a connection or for a process)
stops **every** Fire thread until it returns. `threads:sleep`, `t.join()` and
[`c.receive()`](channels.md) wait for the program itself, and stop only the
thread that calls them.

Modules that wait on the outside world offer `try_*` variants that never
block: they return `nil` (or an empty result) when nothing is ready yet. Use
them in a loop with `threads:yield()` to let the other threads run:

```fire
var client = nil;

while client == nil {
    client = listener.try_accept();
    threads:yield();
}
```
