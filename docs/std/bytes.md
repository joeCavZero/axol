# `bytes`

```fire
import("bytes") as bytes;
```

Numbers as bytes and back, for files and protocols in binary, and bytes as text in
hexadecimal. Bytes are a `vec` of `byte`, as in `fs:read_bytes`.

| Function                              | Result                                                |
|---------------------------------------|-------------------------------------------------------|
| `encode(value, type, order)`          | the bytes of `value`                                  |
| `decode(v, type, order, offset)`      | the number whose bytes start at `offset` (0 without one) |
| `size(type)`                          | how many bytes the type takes, `int`                  |
| `to_hex(v)`                           | two lower case digits for each byte, `string`         |
| `from_hex(s)`                         | the bytes, or `nil` if `s` is not valid               |

```fire
bytes:encode(1, "i32", "be");                 // [0, 0, 0, 1]
bytes:encode(1, "i32", "le");                 // [1, 0, 0, 0]
bytes:decode([0b, 0b, 1b, 0b], "u16", "be", 2);   // 256u

bytes:to_hex([222b, 173b]);                   // "dead"
bytes:from_hex("DEAD");                       // [222, 173]
```

[`examples/bytes_bits.fire`](../../examples/bytes_bits.fire) writes and reads a
header.

## Types

`type` is a string, and each one goes with one type of Fire, as in
[`ffi`](ffi.md):

| `type`                             | Fire   |
|------------------------------------|--------|
| `"i8"`, `"i16"`, `"i32"`, `"i64"`  | `int`  |
| `"u8"`                             | `byte` |
| `"u16"`, `"u32"`, `"u64"`          | `uint` |
| `"f32"`                            | `f32`  |
| `"f64"`                            | `f64`  |

Nothing is converted: `bytes:encode(1, "u16", "le")` is an error, since `1` is an
`int`. Write `1u`.

A number that does not fit is an error, and never cut:

```text
bytes:encode() 200 is out of range for "i8" (-128 to 127)
```

## Order

`order` is always given, since both are common and mixing them up gives wrong
numbers without any error:

- `"le"`, little-endian: the lowest byte first. Most processors and many file
  formats.
- `"be"`, big-endian: the highest byte first. The order of network protocols.

## Errors

- `decode` ignores the bytes after the number. If there are not enough, the error
  says how many are missing:

  ```text
  bytes:decode() "i32" takes 4 bytes, but there are only 3 from offset 1: 1 missing
  ```

- `from_hex` takes upper and lower case. It gives `nil` for text with an odd
  number of digits, or with anything else in it, spaces and `0x` included.
