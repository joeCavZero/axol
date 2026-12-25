# Documentation comments

A comment that starts with `///` documents the declaration below it, and one
that starts with `//!` documents the whole file. [Editors](editor.md) show them
when the mouse is over the name, anywhere it is used, next to the name in the list
of what can be written, and next to the arguments of a call. In `Point(`, that is
the `///` of its `__new` or, if it has none, the one of the type.

To Fire they are comments like any other: they never change what a program does.

```fire
//! Shapes and their areas.
//!
//! All the sizes are in **pixels**.

/// To write numbers.
import("strings") as _strings;

/// How many sides a square has.
const SIDES = 4;

/// How many shapes were made so far.
var made = 0;

/// The area of a square.
///
/// - `side`: how long each side is.
func area(side: int) -> int {
    return side * side;
}

/// The bigger of two numbers: `a biggest b`.
oper biggest(a, b) {
    if a > b { return a; }

    return b;
}

/// A square, with its place on the screen.
type Square {
    /// How long each side is. It is never negative.
    var side: int;

    /// `Square(2)`
    func __new(side) { return Square:{side = side}; }

    /// The square as a text: `[2]`.
    func text(self) -> string { return "[" .. _strings:from(self.side) .. "]"; }
}

/// Names for the sizes that are used the most.
mod sizes {
    /// The size of an icon.
    const SMALL = 16;
}

/// The old name of `area`.
area as square_area;
```

## Rules

- **`///` goes in the lines right above the declaration**, with no blank line
  and nothing else between them. It can be above a `func`, `oper`, `type`,
  `mod`, `var`, `const`, a field, a method, an import or a `value as name;`.
  Both names of `var a, b = 1, 2;` get the same text.
- **`//!` goes at the top of the file**, before any code. There can be blank
  lines and other comments around it.
- The text is Markdown. The slashes are left out, and one space after them, if
  there is one: any other is part of the text, as in a list inside another.
- `////` and `/** */` are ordinary comments, and so is a `///` at the end of a
  line of code.
- A `///` that is not above a declaration documents nothing. It is not an error,
  and there is no warning.

## Names from other files

An import shows the `//!` of the file it brings, and another name of something
shows the `///` of the original. So this file has no need to repeat any:

```fire
import("/geometry/square") as _square;

_square:area as square_area;
```

A `///` above one of these lines is shown instead of the original.

The library [`vec2`](../examples/libraries/vec2/src/mod.fire) is documented this
way.
