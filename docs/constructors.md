# Constructors

Calling a custom type, `T(args...)`, runs its constructor: the `__new`
method, called with only the arguments of the call. `__new` builds the object
itself and returns it.

```fire
type Point {
    var x: int;
    var y: int;

    func __new(x, y) {
        return Point:{x = x, y = y};
    }
}

func main() {
    var a = Point(1, 2);            // runs Point.__new(1, 2)
    var b = Point:{x = 3, y = 4};   // always works, with or without __new
}
```

- `__new` follows the usual Fire call rules: missing arguments are `nil`,
  extra arguments are dropped, and a variadic `__new(all...)` gets them all.
- Its return value is not checked. By convention it is an object of the type.
- An error inside `__new` is an error of the call `T(...)`, so
  `try T(...) else ...` catches it.
- Calling a type without `__new` is an error:
  `type has no constructor: declare 'func __new(...)' or build it with T:{...}`.
  A `__new` that is not a function is an error too. Values other than types
  (objects, numbers, strings, modules...) are not callable.

## Subtypes

A subtype inherits `__new` like any other field, and the inherited `__new`
still builds the **parent** type:

```fire
type Point3 : Point {
    var z: int;
}

Point3(1, 2);   // a Point: Point's __new returns Point:{...}
```

To build itself, a subtype declares its own `__new`:

```fire
type Point3 : Point {
    var z: int;

    func __new(x, y, z) {
        return Point3:{x = x, y = y, z = z};
    }
}

Point3(1, 2, 3);   // a Point3
```

## Script mode

In script mode, top-level names are locals of the script, and functions
cannot see them. A type declared in a script therefore cannot name itself in
its `__new`. Declare such types in a module (modules always load in program
mode) and import it: `geo:Point(1, 2)` works in a script.
