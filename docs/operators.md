# Operators on your types

An operator on an object runs a method of its type:

```fire
type Vec2 {
    var x; var y;

    func __new(x, y) { return Vec2:{x = x, y = y}; }
    func __add(self, other) { return Vec2(self.x + other.x, self.y + other.y); }
    func __multiply(self, n) { return Vec2(self.x * n, self.y * n); }
}

Vec2(1, 2) + Vec2(3, 4);   // runs a.__add(b)
Vec2(1, 2) * 2;            // the right side can be any value
```

[`examples/operators.fire`](../examples/operators.fire) shows more.

| Operator           | Method            | Operator           | Method            |
|--------------------|-------------------|--------------------|-------------------|
| `a + b`            | `__add`           | `a & b`            | `__and`           |
| `a - b`            | `__subtract`      | `a \| b`           | `__or`            |
| `a * b`            | `__multiply`      | `!a`               | `__not`           |
| `a / b`            | `__divide`        | `a < b`            | `__less`          |
| `a ** b`           | `__power`         | `a <= b`           | `__less_equal`    |
| `a % b`            | `__remainder`     | `a > b`            | `__greater`       |
| `-a`               | `__negate`        | `a >= b`           | `__greater_equal` |
| `a .. b`           | `__concat`        | `a == b`, `a != b` | `__equal`         |

- **Only the left operand is asked.** `v * 2` runs `v.__multiply(2)`, but
  `2 * v` is an error: an `int` has no `__multiply`.
- A subtype inherits these methods and can replace them, like any other.
- The method can return anything, except `__equal`.
- `a += b` is `a = a + b`, and `a++` is `a = a + 1`, so `__add` gets the `1`.
  The same goes for the other operators.
- The four comparisons are separate: `__less` does not give you `>`.
- `&&` and `||` have no method: they only take bools.
- An error inside the method is an error of the operator. `try` takes a call,
  so put the operator in a function to catch it.

Without the method, the error says which one is missing:

```text
cannot apply '+' to object and object: the left type has no __add
```

The numbers of Fire have no operators for their **bits**: `6 & 3` is an error. Those
operations are functions of [`bits`](std/bits.md), such as `bits:and(6, 3)`.

## Equality

Without `__equal`, two objects are equal only if they are the same object. With
it, `==` runs the method and `!=` is always the opposite. There is no
`__not_equal`.

```fire
type Point {
    var x; var y;

    func __equal(self, other) {
        return other impls Point && self.x == other.x && self.y == other.y;
    }
}

Point:{x = 1, y = 2} == Point:{x = 1, y = 2};   // true
```

- It must return a `bool`.
- `other` can be any value, even of another type, so check it first, as above.
  (`other is Point` works too, if the type declares `var __type = Point;`.)
- Comparing with `nil` never runs it: `p == nil` is always `false`.
- `match` compares with `==`, so it uses `__equal` too, of the value being
  matched.
- **`contains` and `index_of` do not use it**: they keep comparing objects by
  identity. To search with `__equal`, write
  `v.anys(func(item, x) { return item == x; }, wanted)`.
- An `__equal` that compares other objects with `==`, which compare others, and
  so on, can go 100 levels deep: see
  [Recursion](std/README.md#recursion).
