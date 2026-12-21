# `strings`

```fire
import("strings") as strings;
```

Indexes and lengths count **characters** (Unicode scalar values), never
bytes, except `byte_len`. `"ação"` has `len` 4 and `byte_len` 6. An index
out of range is an error.

Functions are called on the module (`strings:len(s)`); strings have no
methods (`s.len()` does not exist).

## Size and tests

| Function               | Result                                     |
|------------------------|--------------------------------------------|
| `len(s)`               | number of characters, `int`                |
| `byte_len(s)`          | number of UTF-8 bytes, `int`               |
| `is_empty(s)`          | `bool`                                     |
| `starts_with(s, p)`    | `bool`                                     |
| `ends_with(s, p)`      | `bool`                                     |
| `contains(s, sub)`     | `bool`                                     |

## Transformations

| Function                       | Result                                                      |
|--------------------------------|-------------------------------------------------------------|
| `upper(s)`, `lower(s)`         | Unicode case mapping                                        |
| `trim(s)`, `trim_start(s)`, `trim_end(s)` | without Unicode whitespace at the ends          |
| `reverse(s)`                   | characters in reverse order                                 |
| `replace(s, from, to)`         | every `from` replaced; an empty `from` is an error          |
| `repeat(s, n)`                 | `s` repeated `n` times                                      |
| `slice(s, start, end)`         | characters `start` up to, not including, `end`              |
| `pad_start(s, width, fill)`    | `fill` before `s` up to `width` characters                  |
| `pad_end(s, width, fill)`      | `fill` after `s` up to `width` characters                   |

`fill` must be exactly one character. If `s` already has `width` characters
or more, `pad_*` returns `s`.

```fire
strings:slice("ação", 1, 3);        // "çã"
strings:pad_start("7", 3, "0");     // "007"
strings:replace("a-b-c", "-", "+"); // "a+b+c"
```

## Search

| Function           | Result                                                   |
|--------------------|----------------------------------------------------------|
| `find(s, sub)`     | character index of the first `sub`, or `nil`            |
| `rfind(s, sub)`    | character index of the last `sub`, or `nil`             |

## Splitting and joining

| Function          | Result                                                                    |
|-------------------|---------------------------------------------------------------------------|
| `split(s, sep)`   | `vec` of the parts, empty ones included; an empty `sep` is an error (use `chars`) |
| `lines(s)`        | `vec` of lines, split on `\n` and `\r\n`; a final line ending adds no empty line |
| `words(s)`        | `vec` of the parts between Unicode whitespace, never empty                |
| `join(v, sep)`    | the items joined with `sep`; every item must be a string                  |
| `chars(s)`        | `vec` of one-character strings                                            |

```fire
strings:split("a,,b", ",");          // ["a", "", "b"]
strings:join(["a", "b"], ", ");      // "a, b"
strings:join([1, 2], ", ");          // error: item 0 is int: convert it with strings:from(x)
```

## Bytes

| Function          | Result                                           |
|-------------------|--------------------------------------------------|
| `bytes(s)`        | the UTF-8 bytes, a `vec` of `byte`               |
| `from_bytes(v)`   | the string, or `nil` if `v` is not valid UTF-8   |

## Parsing and conversion

| Function          | Result                                                             |
|-------------------|--------------------------------------------------------------------|
| `parse_int(s)`    | the `int`, or `nil`                                                |
| `parse_uint(s)`   | the `uint`, or `nil`                                               |
| `parse_float(s)`  | the `f64`, or `nil` (`"1.5"`, `"-2e3"`, `"inf"` and `"NaN"` parse) |
| `from(value)`     | the text `io:print(value)` writes, `__string` included             |

There is no implicit trim: `strings:parse_int(" 1")` is `nil`. Trim first.

```fire
strings:parse_int("42");             // 42
strings:parse_int("4x");             // nil
strings:from([1, "a"]);              // "[1, \"a\"]"
```
