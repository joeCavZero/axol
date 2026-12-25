# `bits`

```fire
import("bits") as bits;
```

The bits of an `int`, a `uint` or a `byte`. Fire has no operators for them: `&&` and
`||` are for bools, and `&`, `|` and `!` [do not do this](../operators.md).

| Function                           | Result                                                   |
|------------------------------------|----------------------------------------------------------|
| `and(a, b)`, `or(a, b)`, `xor(a, b)` | the two combined, bit by bit                           |
| `not(a)`                           | every bit inverted                                       |
| `shl(a, n)`                        | the bits `n` positions up; the ones past the top are lost |
| `shr(a, n)`                        | the bits `n` positions down                              |
| `rotl(a, n)`, `rotr(a, n)`         | the same, but what goes out at one end comes in at the other |
| `count_ones(a)`, `count_zeros(a)`  | how many bits are 1, or 0, `int`                         |
| `leading_zeros(a)`                 | how many are 0 above the highest 1, `int`                |
| `trailing_zeros(a)`                | how many are 0 below the lowest 1, `int`                 |
| `get(a, i)`                        | whether the bit `i` is 1                                 |
| `set(a, i, on)`                    | `a` with the bit `i` as `on`, a `bool`                   |
| `width(a)`                         | how many bits the type has, `int`                        |

```fire
bits:and(12, 10);          // 8
bits:or(12b, 3b);          // 15b
bits:shl(1u, 10);          // 1024u
bits:set(0, 3, true);      // 8
bits:get(8, 3);            // true
```

- `a` and `b` must be of the same type, which is also the type of the result.
- Positions count from 0, the lowest bit. `n` and `i` are an `int` from 0 to
  `width(a) - 1`, and any other is an error.
- `width` is 8 for a `byte`, and 64 for `int` and `uint` on a 64-bit system.
- For 0, `leading_zeros` and `trailing_zeros` give the width.
- An `int` is in two's complement: `bits:not(0)` is `-1`.
- **`shr` of an `int` keeps the sign**: `bits:shr(-8, 1)` is `-4`. To bring in zeros
  at the top, work with a `uint`.
