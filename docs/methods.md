# Methods of built-in values

Vectors, strings, maps, objects, types, modules and threads have methods that
need no import:

```fire
import("io") as io;

func main() {
    const v = [3, 1, 2];
    v.sort();
    io:println(v, "a,b".split(","), {"a" = 1}.get("b", 0));
}
```

[`examples/methods.fire`](../examples/methods.fire) shows them at work.

- A **field or member of yours wins**: if an object has a field `len`,
  `o.len` is that field.
- Every length and index is an `int`, and an index out of range is an error.
- A method called on a value that does not have it fails with, for example,
  `push() is not supported for string`. A number, a bool or `nil` has no
  methods at all: Fire fails with `expected a reference`.
- Errors count the arguments you write: in `v.insert("a", 1)`, `"a"` is
  argument 1.

## `const` and `freeze`

They protect different things:

- **`const` protects the name.** `const v = [1];` can't become another
  vector, but the vector itself can change: `v.push(2)` works.
- **`freeze()` protects the value.** Nothing can change it any more, through
  any name.

```fire
const a = [1];
a.push(2);                              // fine: a is [1, 2]
a = [3];                                // error: a is const

var b = [1].freeze();
b.push(2);                              // error: cannot modify a frozen vector
b = [3];                                // fine: b now names another vector

const CORES = ["azul", "verde"].freeze();   // neither can change
```

| Declaration                | `x = ...` | `x.push(1)`, `x[0] = 1` |
|----------------------------|-----------|-------------------------|
| `var x = [1];`             | yes       | yes                     |
| `const x = [1];`           | no        | yes                     |
| `var x = [1].freeze();`    | yes       | no                      |
| `const x = [1].freeze();`  | no        | no                      |

- `freeze()` returns the value itself, so it fits in a declaration, globals
  included.
- It is deep: the vectors, maps and objects inside are frozen too. It does not
  enter types, modules, functions or threads. Nothing unfreezes a value.
- `copy()`, `slice()`, `concat()`, `transform()` and `filter()` of a frozen vector
  (and `copy()` of a frozen map) give a new container that is **not** frozen.
  The items inside it are the same ones, so frozen items stay frozen.
- Strings never change: `freeze()` returns the string and `is_frozen()` is
  always `true`.

A member of an imported module can't be assigned (`lib:counter = 1` is an
error, even for a `var`): see [projects.md](projects.md#visibility).

## `vec`

| Method               | Changes `v` | Result                                                       |
|----------------------|-------------|--------------------------------------------------------------|
| `len()`              | no          | number of items                                              |
| `is_empty()`         | no          | `bool`                                                       |
| `first()`, `last()`  | no          | the item, or `nil` if `v` is empty                           |
| `push(x)`            | **yes**     | `nil`                                                        |
| `insert(i, x)`       | **yes**     | `nil`; `i` may be `v.len()`                                  |
| `clear()`            | **yes**     | `nil`                                                        |
| `extend(other)`      | **yes**     | `nil`; `other` may be `v`                                    |
| `sort()`             | **yes**     | `nil`                                                        |
| `sort_by(f)`         | **yes**     | `nil`                                                        |
| `reverse()`          | **yes**     | `nil`                                                        |
| `pop()`              | **yes**     | the last item, or `nil` if `v` is empty                      |
| `remove(i)`          | **yes**     | the item removed                                             |
| `slice(start, end)`  | no          | a new vector, `end` not included                             |
| `copy()`             | no          | a new vector with the same items (shallow)                   |
| `concat(other)`      | no          | a new vector                                                 |
| `join(sep)`          | no          | a string; every item must be a string                        |
| `contains(x)`        | no          | `bool`                                                       |
| `index_of(x)`        | no          | the index of the first `x`, or `nil`                         |
| `sum()`              | no          | the total; `0` if `v` is empty                               |
| `min()`, `max()`     | no          | the number, or `nil` if `v` is empty                         |
| `transform(f)`       | no          | a new vector with what `f` returns for each item             |
| `filter(f)`          | no          | a new vector with the items for which `f` is `true`          |
| `reduce(initial, f)` | no          | the last result of `f(accumulated, item)`                    |
| `some(f)`, `all(f)`  | no          | `bool`; they stop at the first item that decides             |
| `find(f)`            | no          | the first item for which `f` is `true`, or `nil`             |
| `freeze()`           | freezes     | `v`                                                          |
| `is_frozen()`        | no          | `bool`                                                       |

- `contains` and `index_of` compare numbers, strings, bools and `nil` by
  value and anything else by reference, even objects with an
  [`__equal`](operators.md#equality). Values of different types are not
  equal, which is not an error: `[1].contains("1")` is `false`.
- `sum`, `min` and `max` need numbers of one type. A total that does not fit
  the type is an error. `min` and `max` are NaN if any item is.
- `sort` takes numbers of one type (NaN goes last) or strings (by code
  point).

### Methods that take a function

`transform`, `filter`, `reduce`, `some`, `all`, `find` and `sort_by` pass any extra
argument on to every call, after their own:

```fire
v.filter(func(x, min) { return x > min; }, 10);              // f(item, extras...)
v.reduce(0, func(acc, x, k) { return acc + x * k; }, 2);     // f(accumulated, item, extras...)
v.sort_by(func(a, b, desc) {                                 // f(a, b, extras...)
    if desc { return a > b; }
    return a < b;
}, true);
```

- `sort_by(f)`: `f(a, b)` returns `true` if `a` comes before `b`. The sort is
  stable. With an `f` that contradicts itself the order is unspecified, but no
  item is lost.
- `some`, `all`, `filter`, `find` and `sort_by` need `f` to return a `bool`.
- `f` can be a Fire function, a native one (`strings:from`) or a type with a
  constructor.
- They walk a copy of the items made when the method is called, so `f` can
  change or freeze `v`. `sort_by` replaces the contents of `v` at the end,
  whatever `f` did to it, and fails if `f` froze it.
- An error inside `f` is an error of the method: `try v.filter(f) else []`
  catches it. If `f` fails in `sort_by`, `v` stays as it was.
- `f` runs to its end before anything else: `threads:yield()` and
  `threads:sleep()` do not wait inside it, and `t.join()` is an error if `t`
  is not done yet.
- At most 100 of these calls can be waiting for each other (a function that
  calls `v.filter(...)` inside another `filter`, and so on); beyond that it is
  a `stack overflow` error: see [Recursion](std/README.md#recursion).

## `string`

Strings never change: every method returns a new value.

Indexes and lengths count **characters** (Unicode scalar values), never
bytes, except `byte_len`: `"ação".len()` is 4 and `"ação".byte_len()` is 6.

| Method                                | Result                                                       |
|---------------------------------------|--------------------------------------------------------------|
| `len()`                               | number of characters                                         |
| `byte_len()`                          | number of UTF-8 bytes                                        |
| `is_empty()`                          | `bool`                                                       |
| `trim()`, `trim_start()`, `trim_end()` | without Unicode whitespace at the ends                      |
| `upper()`, `lower()`                  | Unicode case mapping                                         |
| `reverse()`                           | the characters in reverse order                              |
| `split(sep)`                          | `vec` of the parts, empty ones included; an empty `sep` is an error (use `chars`) |
| `lines()`                             | `vec` of lines, split on `\n` and `\r\n`; a final line ending adds no empty line |
| `words()`                             | `vec` of the parts between Unicode whitespace, never empty   |
| `chars()`                             | `vec` of one-character strings                               |
| `bytes()`                             | the UTF-8 bytes, a `vec` of `byte`                           |
| `contains(s)`, `starts_with(s)`, `ends_with(s)` | `bool`                                             |
| `find(s)`, `rfind(s)`                 | character index of the first / last `s`, or `nil`            |
| `replace(from, to)`                   | every `from` replaced; an empty `from` is an error           |
| `repeat(n)`                           | the string `n` times                                         |
| `slice(start, end)`                   | characters `start` up to, not including, `end`               |
| `pad_start(width, fill)`              | `fill` (exactly one character) before it, up to `width` characters |
| `pad_end(width, fill)`                | the same, after it                                           |
| `code(i)`                             | the code point of the character at `i`, `int`: `"a".code(0)` is 97 |
| `is_alphabetic()`, `is_alphanumeric()` | whether every character is a letter, or a letter or a number |
| `is_digit()`                          | whether every character is one of `0` to `9`                 |
| `is_numeric()`                        | the same for the numbers of any script, `"½"` included       |
| `is_upper()`, `is_lower()`            | whether every character is an upper case, or lower case, letter |
| `is_whitespace()`                     | whether every character is a space, a line ending or the like |
| `parse_int()`, `parse_uint()`, `parse_float()` | the `int`, `uint` or `f64`, or `nil`                |
| `freeze()`                            | the string itself                                            |
| `is_frozen()`                         | `true`                                                       |

There is no implicit trim: `" 1".parse_int()` is `nil`. `parse_float` also
accepts `"-2e3"`, `"inf"` and `"NaN"`.

The `is_*` methods about characters look at all of them, by the rules of Unicode, and
are `false` for `""`. So `"Ana".is_upper()` is `false`, and so is
`"A1".is_upper()`, since `1` has no case.

To read numbers, use `is_digit()`: `is_numeric()` is also `true` for `"½"` and `"٣"`,
which `parse_int()` does not read.

`strings:from_code(n)` is the reverse of `code(i)`.

Turning other values into strings is in the [`strings`](std/strings.md)
module.

## `map`

`has`, `remove`, `len` and `keys` are Fire's own.

| Method              | Changes `m` | Result                                                      |
|---------------------|-------------|-------------------------------------------------------------|
| `len()`             | no          | number of entries                                           |
| `has(key)`          | no          | `bool`                                                      |
| `keys()`            | no          | a new vector of keys, in insertion order                    |
| `values()`          | no          | a new vector of values, in insertion order                  |
| `get(key, default)` | no          | the value, or `default` (`nil` if omitted) without the key  |
| `is_empty()`        | no          | `bool`                                                      |
| `remove(key)`       | **yes**     | whether the key was there                                   |
| `clear()`           | **yes**     | `nil`                                                       |
| `merge(other)`      | **yes**     | `nil`; `other` wins on repeated keys, which keep their place |
| `copy()`            | no          | a new map with the same values (shallow)                    |
| `freeze()`          | freezes     | `m`                                                         |
| `is_frozen()`       | no          | `bool`                                                      |

## `object`, `type` and `module`

| Method        | On                         | Result                                         |
|---------------|----------------------------|------------------------------------------------|
| `len()`       | `object`, `type`, `module` | how many names `keys()` gives                  |
| `keys()`      | `object`, `type`, `module` | the names, in alphabetical order               |
| `freeze()`    | `object`                   | the object, now frozen                         |
| `is_frozen()` | `object`                   | `bool`                                         |

For an object, `keys()` gives the fields `io:println` shows: fields holding a
function (its methods) are left out. For a type or a module, it gives every
name declared.

## `thread`

`pause()`, `resume()`, `cancel()`, `state()`, `is_finished()`, `join()` and
`get(default)`: see [`threads`](std/threads.md).
