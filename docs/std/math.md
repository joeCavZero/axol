# `math`

```fire
import("math") as math;
```

There is no `math:pow`: Fire's `**` operator already raises `int`, `uint`,
`byte`, `f32` and `f64` values (`2 ** 10` is `1024`,
`2.0f64 ** 0.5f64` is `1.4142135623730951`).

## Constants

| Name            | Type   | Value                      |
|-----------------|--------|----------------------------|
| `math:pi`       | `f64`  | π                          |
| `math:tau`      | `f64`  | 2π                         |
| `math:e`        | `f64`  | Euler's number             |
| `math:inf`      | `f64`  | positive infinity          |
| `math:nan`      | `f64`  | not a number               |
| `math:int_min`  | `int`  | smallest `int`             |
| `math:int_max`  | `int`  | largest `int`              |
| `math:uint_max` | `uint` | largest `uint`             |

## Float functions

They take an `f32` or an `f64` and return the same type. An integer is an
error, so convert it first: `math:sqrt(n as f64)`. Note that a float literal
without a suffix is an `f32` (`4.0`); write `4.0f64` for an `f64`.

| Function                                           | Result                                    |
|----------------------------------------------------|-------------------------------------------|
| `sin(x)`, `cos(x)`, `tan(x)`                       | trigonometry, in radians                  |
| `asin(x)`, `acos(x)`, `atan(x)`                    | inverse trigonometry                      |
| `atan2(y, x)`                                      | angle of the point `(x, y)`               |
| `sinh(x)`, `cosh(x)`, `tanh(x)`                    | hyperbolic functions                      |
| `sqrt(x)`, `cbrt(x)`                               | square and cube root                      |
| `exp(x)`, `ln(x)`, `log(x, base)`, `log2(x)`, `log10(x)` | exponential and logarithms          |
| `hypot(x, y)`                                      | `sqrt(x*x + y*y)` without overflow        |
| `floor(x)`, `ceil(x)`, `trunc(x)`, `fract(x)`      | rounding down, up, toward zero; fraction  |
| `round(x)`                                         | nearest integer; halfway rounds **away from zero** (`round(2.5)` is `3`, `round(-2.5)` is `-3`) |
| `to_radians(x)`, `to_degrees(x)`                   | angle conversion                          |
| `is_nan(x)`, `is_finite(x)`, `is_infinite(x)`      | `bool`                                    |

Functions of two floats need both of the same type:
`math:atan2(1.0, 2.0f64)` is an error.

```fire
io:println(math:sqrt(2.0f64));        // 1.4142135623730951
io:println(math:sqrt(4.0));           // 2 (an f32)
io:println(math:round(-2.5f64));      // -3
```

## Numeric functions

They take `int`, `uint`, `byte`, `f32` or `f64`, all arguments of the same
type, and return that type.

| Function           | Result                                                          |
|--------------------|-----------------------------------------------------------------|
| `abs(x)`           | absolute value; `abs(math:int_min)` is a numeric overflow error |
| `sign(x)`          | `-1`, `0` or `1` in the type of `x` (`uint`/`byte`: `0` or `1`; a float NaN gives NaN, and `-0.0` gives `-0.0`) |
| `min(a, b)`        | the smaller one                                                 |
| `max(a, b)`        | the larger one                                                  |
| `clamp(x, lo, hi)` | `x` limited to `[lo, hi]`; `lo > hi` is an error                |
| `gcd(a, b)`        | greatest common divisor (`int` or `uint`), never negative      |
| `lcm(a, b)`        | least common multiple (`int` or `uint`), overflow is an error  |

```fire
io:println(math:min(3, 7));           // 3
io:println(math:clamp(15, 0, 10));    // 10
io:println(math:gcd(12, -18));        // 6
math:min(1, 2.0);                     // error: arguments of the same type
```
