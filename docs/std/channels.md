# `channels`

```fire
import("channels") as channels;
```

A channel is a queue that [threads](threads.md) use to pass values to each
other. One thread sends, and another one receives, waiting if there is nothing
yet.

```fire
import("io") as io;
import("threads") as threads;
import("channels") as channels;

func produce(c, n) {
    for (var i = 0; i < n; i++) { c.send(i * i); }
    c.close();
}

func main() {
    const c = channels:new();
    threads:spawn(produce, c, 5);

    loop {
        const x = c.receive();          // only this thread waits
        if x == nil { break; }
        io:println(x);
    }
}
```

[`examples/channels.fire`](../../examples/channels.fire) also has two threads that
share the work.

`channels:new()` returns a `channels:Channel`, open and empty:

| Method          | Result                                                               |
|-----------------|----------------------------------------------------------------------|
| `send(x)`       | adds `x` to the end; never waits                                     |
| `receive()`     | removes the first item and gives it, waiting for one if there is none; `nil` when the channel is closed and empty |
| `try_receive()` | removes the first item and gives it, or `nil` if there is none now   |
| `close()`       | nothing else can be sent; closing twice does nothing                 |
| `is_closed()`   | `bool`                                                               |
| `len()`         | how many items were sent and not received yet, `int`                 |

- A channel has no limit of size: a thread that sends faster than the others
  receive fills the memory.
- Each item goes to **one** thread. With more than one waiting, which of them gets
  it is not defined.
- Items go out in the order they were sent.
- `send(nil)` is an error, since `nil` is what `receive()` gives at the end. So is
  sending to a closed channel.
- What was sent before `close()` can still be received. `close()` wakes every
  thread that is waiting, and each gets `nil`.
- `nil` from `try_receive()` says that there is nothing **now**: `is_closed()` tells
  whether more can come.
- A channel is a value, not a [handle](README.md#handles): it is collected like
  any other, even if it was never closed. Close it to tell who receives that it is
  over.
- `io:println(c)` writes `channels:Channel (2 waiting, open)`, where 2 is `len()`.
- `receive()` takes an item out, so a [frozen](../methods.md#const-and-freeze)
  channel can't do it, nor `send`, `try_receive` or `close`.

## Waiting

`receive()` stops only the thread that calls it, not the whole program as the
calls that wait for the system do.

If no thread can go on, since all of them wait and nobody is left to send, the
program ends with code 1:

```text
error: invalid state: deadlock: every thread is waiting and none can wake the others
```

The usual reason is a producer that ended without calling `close()`, also because
it failed: an error in a thread is only seen by who
[joins it](threads.md#when-a-thread-fails).

Inside a function called by a method, such as `v.transform(f)`, or by `__string`,
no other thread runs. There `receive()` works if there is an item, or if the
channel is closed, and otherwise is an error, as `join()` is:

```text
channels:Channel.receive() can't wait inside a function called by a method, such as v.transform(f): no other thread runs until the method returns
```

While the globals of an imported module get their values, only the threads that
this module started run: a `receive()` there does not see what the others would
send. After that they all run together.
