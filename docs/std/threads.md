# `threads`

Green threads: they take turns on a single OS thread, and Fire decides whose
turn it is. A call that blocks stops all of them (see
[Blocking and green threads](README.md#blocking-and-green-threads)).

```fire
import("io") as io;
import("threads") as threads;

func double(n) {
    threads:sleep(10);
    return n * 2;
}

func main() {
    var a = threads:spawn(double, 1);
    var b = threads:spawn(double, 2);

    io:println(a.join() + b.join());   // 6
}
```

| Function            | Description                                                   |
|---------------------|---------------------------------------------------------------|
| `spawn(f, args...)` | runs `f(args...)` in a new thread and returns the thread      |
| `yield()`           | lets the other threads run                                    |
| `sleep(ms)`         | stops the current thread for at least `ms` milliseconds       |

- `spawn` takes a function: one of yours, a `func(...) { ... }` or one of the std,
  such as `io:println`. A type is not one, even if `T(...)` creates objects: write
  `threads:spawn(func(x) { return T(x); }, 1)`.
- `ms` is an `int` or a `uint`. A negative one is an error.

When `main` returns, the program ends, and the threads still running are
abandoned.

Threads pass values to each other with [`channels`](channels.md).

A thread that an imported module starts in its globals goes on after the import, as
one started in the main file does.

## Methods of a thread

| Method          | Description                                                       |
|-----------------|-------------------------------------------------------------------|
| `join()`        | waits until the thread is done and returns its value; if it failed, its error is raised |
| `get(default)`  | does not wait: its value, its error if it failed, or `default` (`nil` without one) if it has no value yet |
| `state()`       | `"running"`, `"sleeping"`, `"waiting"`, `"paused"`, `"finished"`, `"failed"` or `"cancelled"` |
| `is_finished()` | whether it is done: finished, failed or cancelled                 |
| `pause()`       | stops it until `resume()`                                         |
| `resume()`      | lets a paused thread go on                                        |
| `cancel()`      | ends it for good, without a value                                 |

`pause` and `cancel` do nothing to a thread that is done.

### `join`

```fire
var v = t.join();              // waits; if t failed, the error goes up from here
var v = try t.join() else 0;   // 0 if t failed
```

- It can be called again, by any thread: the answer is the same.
- A cancelled thread has no value: `join()` returns `nil`.
- A thread that joins itself is an error.
- Inside a function called by a method, such as `v.transform(f)`, no other
  thread runs, so `join()` is an error if the thread is not done yet.
- Two threads that join each other, or a join of a thread that stays paused,
  wait forever. Only when one of the threads waits for a channel does the program
  notice that none can go on, and [end](channels.md#waiting).

## When a thread fails

Threads are independent. An error that leaves a thread ends that thread only:
the others go on, nothing is printed, and the program can still end with code
0. The error is kept for who asks for the result, with `join()` or `get()`:

```fire
func bad() { throw("broken"); }

func main() {
    var t = threads:spawn(bad);

    threads:sleep(10);      // t failed, and main goes on
    t.state();              // "failed"
    t.join();               // error: broken
}
```

So join every thread whose failure matters, even when you don't need its value.
