# `collections`

```fire
import("collections") as collections;
```

Structures of data for what a `vec` or a `map` does badly:

| Function                    | Result            | For                                                    |
|-----------------------------|-------------------|--------------------------------------------------------|
| `set(items)`                | a `Set`           | values without repetition, and operations between sets |
| `deque(items)`              | a `Deque`         | adding and removing at both ends, such as a queue      |
| `priority_queue(options)`   | a `PriorityQueue` | always taking the smallest, or the largest             |
| `sorted_map()`              | a `SortedMap`     | keys always in order, and ranges of them               |

The argument is always optional.

```fire
import("io") as io;
import("collections") as collections;

func main() {
    const tasks = collections:deque(["wash", "dry"]);
    tasks.push_back("iron");

    while !tasks.is_empty() {
        io:println(tasks.pop_front());   // wash, dry, iron
    }
}
```

[`examples/collections.fire`](../../examples/collections.fire) shows the four.

## What they have in common

- They are values like a `vec`, not [handles](README.md#handles): there is
  nothing to close, and one that is no longer used is collected with its items.
- Each type is exported, so `d is collections:Deque` works.
- `io:println` writes what is inside: `collections:Set [1, "a"]`,
  `collections:Deque [1, 2]`, `collections:SortedMap {1 = "a"}`, and
  `collections:PriorityQueue (3 items)`.
- `==` compares identity: two collections with the same items are different. To
  compare the items, compare their `values()`.
- `values()` and `keys()` give a new `vec`: changing it does not change the
  collection.
- After [`freeze()`](../methods.md#const-and-freeze) only the methods that change
  nothing work. The others fail, as in
  `collections:Deque.push_back() called on a frozen deque`. The items are frozen
  too.
- The fields that start with `__` are internal. A program that writes to them
  breaks the collection, and gets an error for it.

## `collections:Set`

| Method                | Result                                                             |
|-----------------------|--------------------------------------------------------------------|
| `add(x)`              | adds `x`; `true` if it was not there                               |
| `remove(x)`           | removes `x`; `true` if it was there                                |
| `has(x)`              | `bool`                                                             |
| `len()`, `is_empty()` | how many values it has, `int`, and whether there are none          |
| `clear()`             | removes everything                                                 |
| `values()`            | a `vec` with the values, in the order they were added              |
| `union(other)`        | a new `Set`: the values of `s`, then the ones only `other` has     |
| `intersection(other)` | a new `Set`: the values of `s` that `other` has                    |
| `difference(other)`   | a new `Set`: the values of `s` that `other` does not have          |
| `is_subset(other)`    | whether `other` has every value of `s`                             |
| `is_superset(other)`  | whether `s` has every value of `other`                             |
| `is_disjoint(other)`  | whether they have no value in common                               |
| `copy()`              | a new `Set` with the same values, not frozen                       |

- The values are of the types that a `map` takes as a key: `int`, `uint`, `byte`,
  `bool` and `string`. They can be mixed, and `1`, `1u` and `1b` are different
  values.
- An object is refused, since two equal ones would count as different. Add
  something that identifies it, such as an id.
- `other` is another `Set`. For a `vec`, write `s.union(collections:set(v))`.
- `add` and `has` take the same time whatever the size. **`remove` is O(n)**:
  keeping the order means moving the values that came after.

## `collections:Deque`

| Method                          | Result                                                |
|---------------------------------|-------------------------------------------------------|
| `push_back(x)`, `push_front(x)` | adds `x` at that end                                  |
| `pop_back()`, `pop_front()`     | removes the item at that end and gives it, or `nil` if empty |
| `front()`, `back()`             | the item at that end, or `nil` if empty               |
| `get(i)`                        | the item at `i`, from the front; out of range is an error |
| `len()`, `is_empty()`           | how many items it has, `int`, and whether there are none |
| `clear()`                       | removes everything                                    |
| `values()`                      | a `vec` with the items, from the front to the back    |

- Everything at the ends takes the same time whatever the size. In a `vec`,
  `v.remove(0)` moves all the other items.
- `nil` is an item like any other. So a `nil` from `pop_front()` may be an item
  or an empty deque: ask `is_empty()` first if yours can have `nil`.

## `collections:PriorityQueue`

| Method                   | Result                                                       |
|--------------------------|--------------------------------------------------------------|
| `push(value, priority)`  | adds `value`                                                 |
| `pop()`                  | removes the value that comes first and gives it, or `nil` if empty |
| `peek()`                 | the value that comes first, or `nil` if empty                |
| `peek_priority()`        | its priority, or `nil` if empty                              |
| `len()`, `is_empty()`    | how many values it has, `int`, and whether there are none    |
| `clear()`                | removes everything                                           |

```fire
const q = collections:priority_queue({"order" = "max"});
q.push("sweep", 1);
q.push("put out the fire", 9);
q.pop();                        // "put out the fire"
```

- The option `"order"` is `"min"` (the default: the smallest priority goes out
  first) or `"max"`.
- With equal priorities, the first that came goes out first, in both orders.
- A priority is a number or a string. The first one says of which type all of
  them are, even after the queue is empty again. `NaN` is an error.
- `push` and `pop` are O(log n).

## `collections:SortedMap`

| Method                       | Result                                                  |
|------------------------------|---------------------------------------------------------|
| `set(key, value)`            | sets the value of `key`                                 |
| `get(key, default)`          | the value, or `default` (`nil` without one) if there is no `key` |
| `has(key)`                   | `bool`                                                  |
| `remove(key)`                | removes `key`; `true` if it was there                   |
| `len()`, `is_empty()`        | how many keys it has, `int`, and whether there are none |
| `clear()`                    | removes everything                                      |
| `keys()`, `values()`         | a `vec`, in the order of the keys                       |
| `first_key()`, `last_key()`  | the smallest and the largest key, or `nil` if empty     |
| `range(from, to)`            | a `vec` of the keys from `from` up to, but not including, `to` |

```fire
const prices = collections:sorted_map();
prices.set(30, "c");
prices.set(10, "a");
prices.set(20, "b");

prices.keys();          // [10, 20, 30]
prices.range(10, 30);   // [10, 20]
```

- The keys are `int`, `uint`, `byte` or `string`, all of the type of the first
  one, even after the map is empty again. A key of another type is an error, also
  in `get` and `has`. A `bool` is not a key here: Fire has no order for them.
- Strings are in the order of `v.sort()`, by code point: `"Z"` comes before `"a"`.
- `get`, `has` and changing a value that is there are fast. A new key and `remove`
  are O(n): the keys after it have to move.
- `range` with `from` equal to `to`, or after it, is empty.
