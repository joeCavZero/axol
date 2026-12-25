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
- **Functions:** non-variadic C functions with **up to 6 parameters** of the
  scalar and pointer types below. `f32` parameters are supported in
  functions of up to 4 parameters.
- **Not supported:** structs passed or returned by value, callbacks (C
  calling Fire), variadic functions such as `printf`. Binding a variadic
  function is undefined behaviour that Axol cannot detect.
- **What Axol checks:** the Fire type of each argument, integer ranges, the
  number of arguments, null pointers in `read`/`write`/`read_bytes`/
  `write_bytes`, calls after the library was closed, and that `free` only
  gets pointers from `alloc`/`cstring` (never freed twice). Everything else
  is up to you.

## Types

Types are strings. A typo shows up at `bind`, with the list of valid names.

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
| `"cstr"`                               | argument: a `string` (copied into a NUL-terminated buffer that lives only during the call; a NUL inside is an error) or `nil` for NULL. Result: the string copied up to its NUL, or `nil` for NULL; the C memory is not freed |

There are no other aliases. C's `int` is `"i32"` on every supported target,
`long` is `"c_long"`, `size_t` is `"usize"`, `char *` is `"cstr"` (or
`"ptr"` when you manage the memory).

## Libraries

| Function                    | Result                                                          |
|-----------------------------|-----------------------------------------------------------------|
| `open(path)`                | a `ffi:Library`; an error carries the system's message          |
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
| `sizeof(type)`                    | the size of a type in bytes, `int`; `"void"` has none and is an error |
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
and write the pointer as `"ptr"`.

Memory from `alloc` is never freed for you; memory a C function returns is
the C library's to free (call its own free function through `bind`).

## Example: a struct

A C struct is laid out by hand with `alloc` and offsets. Each field starts
at a multiple of its size, and the struct's size is a multiple of its
largest field:

```c
struct Score {
    int32_t id;      // offset 0
    double value;    // offset 8 (aligned to 8)
    uint8_t flags;   // offset 16
};                   // size 24
```

```fire
const s = ffi:alloc(24);

ffi:write(s, "i32", 7);
ffi:write(s, "f64", 0.5f64, 8);
ffi:write(s, "u8", 3b, 16);

io:println(ffi:read(s, "i32"), ffi:read(s, "f64", 8), ffi:read(s, "u8", 16));

some_c_function(s);   // bound with ["ptr"]
ffi:free(s);
```

## How calls work

Each argument travels as a 64-bit integer (integers, bools, pointers,
extended to 64 bits), an `f64` or an `f32`; the result is read the same way
and cut to its declared width. Axol has one precompiled caller per
combination of those classes, and the Rust compiler places each argument as
the target's C calling convention requires. That is why the parameter
count is limited: every extra parameter multiplies the number of callers.
