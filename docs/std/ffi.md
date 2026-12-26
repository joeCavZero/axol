# `ffi`

```fire
import("ffi") as ffi;
```

Calls C functions in dynamic libraries (`.so`, `.dylib`, `.dll`).

> **Unsafe by nature.** A wrong signature is undefined behaviour: it can
> return garbage, corrupt memory or crash the process, and Axol cannot tell.
> Declare each function exactly as its C header does.

## Limits

- **Targets:** 64-bit x86_64 and aarch64, on Linux, macOS and Windows. On
  any other target, `ffi:open` fails with `ffi is not supported on this
  platform`.
- **Functions:** non-variadic C functions with **up to 32 parameters** of the
  types below: scalars, pointers and [structs](#structs).
- **Not supported:** callbacks (C calling Fire) and variadic functions such as
  `printf`. Binding a variadic function is undefined behaviour that Axol cannot
  detect.
- **What Axol checks:** the Fire type of each argument and of each field of a
  struct, integer ranges, the
  number of arguments, null pointers in `read`/`write`/`read_bytes`/
  `write_bytes`, calls after the library was closed, and that `free` only
  gets pointers from `alloc`/`cstring` (never freed twice). Everything else
  is up to you.

## Types

A type is a string or a [struct](#structs). A typo shows up at `bind`, with the
list of valid names.

| Type                                   | Fire value                                       |
|----------------------------------------|--------------------------------------------------|
| `"void"`                               | result only: `nil`                               |
| `"bool"`                               | `bool`                                           |
| `"i8"`, `"i16"`, `"i32"`, `"i64"`, `"isize"` | `int` (range checked)                      |
| `"u8"`                                 | `byte`                                           |
| `"u16"`, `"u32"`, `"u64"`, `"usize"`   | `uint` (range checked)                           |
| `"c_long"`, `"c_ulong"`                | `int` / `uint`; 32 bits on Windows, 64 elsewhere |
| `"f32"`                                | `f32`                                            |
| `"f64"`                                | `f64`                                            |
| `"ptr"`                                | `uint`, an address; `ffi:null` (`0u`) is NULL    |
| `"cstr"`                               | argument: a `string` (copied into a NUL-terminated buffer that lives only during the call; a NUL inside is an error) or `nil` for NULL. Result: the string copied up to its NUL, or `nil` for NULL; the C memory is not freed. It may point inside a `"cstr"` argument, as the one of `strstr` does: it is copied before the argument is freed. A `"ptr"` result may not: [see below](#pointers-into-an-argument) |

There are no other aliases. C's `int` is `"i32"` on every supported target,
`long` is `"c_long"`, `size_t` is `"usize"`, `char *` is `"cstr"` (or
`"ptr"` when you manage the memory).

## Libraries

| Function                    | Result                                                          |
|-----------------------------|-----------------------------------------------------------------|
| `open(path)`                | a `ffi:Library`; an error carries the system's message          |
| `struct(T, fields)`         | a `ffi:Struct`: see [Structs](#structs)                         |
| `library_name(name)`        | `"libname.so"`, `"libname.dylib"` or `"name.dll"`               |

| Method of `ffi:Library`        | Result                                                          |
|--------------------------------|-----------------------------------------------------------------|
| `bind(name, params, result)`   | a Fire function calling the C function `name`; `params` is a vec of types, `result` a type |
| `has(name)`                    | whether the library exports `name`                              |
| `path()`                       | the path it was opened with                                     |
| `close()`                      | unloads it; closing twice does nothing                          |

A bound function checks its arguments before the C call: a wrong count or
type, or an integer out of range, is an error. Calling it after `close()`
is an error: `ffi: library 'libm.so.6' is closed (calling 'sqrt')`. So is any
method of the closed library but `close()`, even `path()`.

A library that is still open when the program ends is not unloaded before the process
ends, so a thread that it started, such as one that plays audio, is not a problem.
`close()` unloads it at once: stop its threads first.

```fire
const libm = ffi:open("libm.so.6");
const pow = libm.bind("pow", ["f64", "f64"], "f64");
const ldexp = libm.bind("ldexp", ["f64", "i32"], "f64");

io:println(pow(2.0f64, 10.0f64));   // 1024
io:println(ldexp(1.5f64, 3));        // 12
```

## Memory

| Name                              | Result                                                         |
|-----------------------------------|----------------------------------------------------------------|
| `null`                            | `0u`, the null pointer                                         |
| `sizeof(type)`                    | the size of a type or of a struct in bytes, `int`; `"void"` has none and is an error |
| `alloc(size)`                     | a pointer to `size` zeroed bytes, aligned to 16; a `size` of 0 is an error |
| `free(ptr)`                       | releases a block from `alloc` or `cstring`                     |
| `cstring(s)`                      | a NUL-terminated copy of `s` (release it with `free`); a NUL inside `s` is an error |
| `read_cstring(ptr)`               | the string at `ptr`, or `nil` for NULL; non-UTF-8 is an error  |
| `read(ptr, type, offset?)`        | the value of `type` at `ptr + offset`                          |
| `write(ptr, type, value, offset?)`| writes `value` as `type` at `ptr + offset`                     |
| `read_bytes(ptr, n)`              | `n` bytes at `ptr`, a `vec` of `byte`                          |
| `write_bytes(ptr, v)`             | copies the bytes of `v` to `ptr`                               |

`offset` is a non-negative `int` in bytes. Reads and writes need no
alignment. A `"cstr"` cannot be written: make one with `ffi:cstring(s)`
and write the pointer as `"ptr"`. With a [struct](#structs), `read` gives a new
object and `write` takes one; if a field is wrong, nothing is written.

Memory from `alloc` is never freed for you; memory a C function returns is
the C library's to free (call its own free function through `bind`).

### Pointers into an argument

Some functions return a pointer to a part of what they got. As a `"cstr"` that
works, since the result is copied before the arguments are freed:

```fire
const strstr = libc.bind("strstr", ["cstr", "cstr"], "cstr");

strstr("one two three", "two");   // "two three"
```

As a `"ptr"`, or as a pointer that C leaves in a field of a struct, it does not:
the argument is already freed when the call returns, and Axol cannot tell. Make
the string with `cstring`, pass it as a `"ptr"` and free it when nothing points to
it any more:

```fire
const find = libc.bind("strstr", ["ptr", "cstr"], "ptr");

const text = ffi:cstring("one two three");
const found = find(text, "two");
io:println(ffi:read_cstring(found));   // two three
ffi:free(text);
```

## Structs

`ffi:struct(T, fields)` describes a C struct whose values are objects of the type
`T`. It goes where the name of a type does: in `bind`, `sizeof`, `read` and `write`.

```fire
type Vector2 { var __type = Vector2; var x: f32; var y: f32; }

type Camera2D {
    var __type = Camera2D;
    var offset: Vector2;
    var target: Vector2;
    var rotation: f32;
    var zoom: f32;
}

const vector2 = ffi:struct(Vector2, [["x", "f32"], ["y", "f32"]]);
const camera2d = ffi:struct(Camera2D, [
    ["offset", vector2], ["target", vector2], ["rotation", "f32"], ["zoom", "f32"]
]);

const to_world = lib.bind("GetScreenToWorld2D", [vector2, camera2d], vector2);
const p = to_world(Vector2:{x = 1.0, y = 2.0}, camera);   // p is Vector2
```

Each field is `[name, type]`, in the order of the C header. The type is a string,
but not `"void"` or `"cstr"` (use `"ptr"` for a `char *`), or another
`ffi:Struct`. `[name, type, n]` is a C array inside the struct, such as
`["params", "f32", 4]`: a `vec` with exactly `n` items.

The layout is the one of C: each field is aligned to its own alignment, and the
size is a multiple of the largest one. There are no packed structs, no unions, no
bit fields and no fields with another alignment (`alignas`).

| Method of `ffi:Struct` | Result                                                     |
|------------------------|------------------------------------------------------------|
| `size()`               | the size in bytes                                          |
| `offset(name)`         | where a field starts, in bytes                             |
| `by_ref()`             | the type of a parameter that is a [pointer to it](#pointers-to-structs) |

- **An argument** is an object of `T`. Its fields follow the rules of the table of
  types, with no conversion: `"f32"` only takes an `f32`. The error says where:
  `DrawCircleV() argument 1: field 'x': expected f32 for "f32", got int`. The bytes
  between the fields are zero.
- **A result** is a new object, made like `T:{...}`: `__new` does not run, and the
  fields of `T` that are not in the struct have their defaults.
- **`T`** must declare each field, with `var`. If it declares `var __type = T;`, the
  objects of other types are errors, and `x is T` works, as with
  [any type](README.md#is-and-impls). Without it, an object of any type without a
  `__type` is accepted, if it has the fields.

The names of the fields are strings, so renaming a field in the editor does not
change them: `ffi:struct` then fails, and says which field is missing.

Make each `ffi:Struct` once, at the top of a file: it is kept until the program
ends.

### Pointers to structs

Many functions take a pointer to a struct to change it. With `by_ref()` they take
the object:

```fire
const update = lib.bind("UpdateCamera", [camera3d.by_ref(), "i32"], "void");

update(camera, 1);   // the fields of `camera` change
```

Axol copies the object to temporary memory, passes its address and, after the
call, writes every field back in the same object. The objects and vecs inside
are kept, and what they hold is what changes: after `const t = camera.target`, `t`
still is the one of `camera`. `nil` passes NULL.

- An object that is frozen, or has a frozen object or vec inside, is an error
  before the call.
- **C must not keep the pointer**: the memory is gone when the call returns. For
  a pointer that lasts, use `alloc` and `write`, and pass it as `"ptr"`.
- A pointer that C leaves in a field, or returns as a `"ptr"`, must not point inside
  a `"cstr"` argument or the copy of an object:
  [both are freed](#pointers-into-an-argument) when the call returns.
- The same object given twice to a call is copied twice, and the last one is the
  one that stays.
- `by_ref()` is only for the parameters of `bind`. A result that is a pointer to a
  struct is a `"ptr"`, for `ffi:read(ptr, camera3d)`.

## How calls work

`bind` classifies the signature once: it finds in which register or in which
bytes of the stack each argument goes, as the C convention of the system says.
There are four: System V (x86_64 on Linux and macOS), Windows x64, AAPCS64
(aarch64) and the one of Apple for aarch64. Structs are what differs the most: the
same `Vector2` goes in one float register, in an integer one or in two float
ones.

Each call writes the arguments in a block of memory, and a small function in
assembly, one for each processor and system, loads the registers and the stack
from it, calls the C function and stores the registers of the result. A result
is then cut to its declared width, since C may leave anything in the rest of the
register.

The arguments on the stack can take up to 64 KB. Only a struct with a large
array gets there, on x86_64 outside of Windows; pass those by pointer.
