# `random`

```fire
import("random") as random;
```

> **Not cryptographic.** The generator is xoshiro256**: fast and
> statistically good, but its output can be predicted. Never use it for
> keys, tokens or passwords.

Without a seed, each process starts from a different state (taken from the
randomness the Rust std uses for hash maps, the clock and the process id).
`random:seed(n)` makes the sequence repeat exactly.

`int`, `uint` and `bool` are Fire keywords and cannot name a module member,
so the functions that return them are `integer`, `unsigned` and `boolean`.

| Function                   | Result                                                          |
|----------------------------|-----------------------------------------------------------------|
| `seed(n)`                  | restarts the sequence from `n` (`int` or `uint`)                |
| `integer(min, max)`        | an `int` in `[min, max]`, both ends included                    |
| `unsigned(min, max)`       | a `uint` in `[min, max]`, both ends included                    |
| `float()`                  | an `f64` in `[0, 1)`                                            |
| `boolean()`                | `true` or `false`                                               |
| `bytes(n)`                 | a `vec` of `n` random bytes                                     |
| `choice(v)`                | a random item of `v`; an empty vec is an error                  |
| `shuffle(v)`               | a **new** vec with the items of `v` in random order; `v` does not change |

`min > max` is an error. Ranges are unbiased: every value is equally likely.

```fire
random:seed(42);

var die = random:integer(1, 6);
var coin = random:boolean();
var deck = random:shuffle(["a", "b", "c"]);
```
