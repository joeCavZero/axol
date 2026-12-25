# `strings`

```fire
import("strings") as strings;
```

Builds strings from other values. What works on an existing string is a
method of the string (`"a,b".split(",")`, `s.len()`), and needs no import:
see [methods](../methods.md#string).

| Function          | Result                                                 |
|-------------------|--------------------------------------------------------|
| `from(value)`     | the text `io:print(value)` writes, `__string` included |
| `from_bytes(v)`   | the string, or `nil` if `v` is not valid UTF-8         |
| `from_code(n)`    | the string with only the character of code point `n`, or `nil` if there is none |

`v` is a `vec` of `byte`, such as `s.bytes()` returns. `n` is an `int`, such as
[`s.code(i)`](../methods.md#string) returns. A negative one, one above 1114111 and
the surrogates, from 55296 to 57343, are not characters.

```fire
strings:from([1, "a"]);              // "[1, \"a\"]"
strings:from_bytes("ação".bytes());  // "ação"
strings:from_bytes([255b]);          // nil
strings:from_code(231);              // "ç"
strings:from_code(55296);            // nil
```

## Moved to methods

The other functions this module had are now methods, with the string first:
`strings:slice(s, 0, 2)` is `s.slice(0, 2)`, and so on. `strings:join(v, sep)`
is `v.join(sep)`, a method of the vector.
