# `net`

```fire
import("net") as net;
```

TCP and UDP over the Rust std (`std::net`). There is no HTTP: the std has
none.

Addresses are `"host:port"` strings: `"127.0.0.1:8080"`, `"[::1]:80"`,
`"localhost:0"`. Port `0` picks a free port; ask the socket for its
`local_addr()` afterwards.

## Blocking and `try_*`

Fire's threads are green threads on **one** OS thread. A call that waits
(`accept`, `read`, `read_line`, `recv`) stops **every** Fire thread until
it returns.

Every wait has a `try_*` twin that never blocks: it returns at once, with
`nil` (or an empty vec for `try_read`) when nothing is ready yet. Loop on it
with `threads:yield()` so the other threads keep running:

```fire
var client = listener.try_accept();

while client == nil {
    threads:yield();
    client = listener.try_accept();
}
```

A program with a single thread can simply use the blocking calls.

## Module

| Function                    | Result                                                              |
|-----------------------------|---------------------------------------------------------------------|
| `resolve(host)`             | `vec` of the IP addresses of `host` (strings); an error if it does not resolve |
| `is_ip(s)`                  | `bool`: an IPv4 or IPv6 address (no port, no brackets)              |
| `is_ipv4(s)`, `is_ipv6(s)`  | `bool`                                                              |
| `connect(addr, timeout_ms?)`| a `net:TcpStream`; tries each address `addr` resolves to, each for at most `timeout_ms` when given (more than 0) |
| `listen(addr)`              | a `net:TcpListener`                                                 |
| `bind(addr)`                | a `net:UdpSocket`                                                   |

## `net:TcpListener`

| Method          | Result                                                     |
|-----------------|------------------------------------------------------------|
| `accept()`      | waits for a client; its `net:TcpStream`                    |
| `try_accept()`  | a waiting client's `net:TcpStream`, or `nil`               |
| `local_addr()`  | the address it listens on                                  |
| `close()`       | stops listening                                            |

## `net:TcpStream`

| Method             | Result                                                                 |
|--------------------|------------------------------------------------------------------------|
| `read(max)`        | waits and returns up to `max` bytes (`vec` of `byte`), or `nil` once the other side has closed |
| `try_read(max)`    | bytes already received, an **empty vec** if none yet, or `nil` once the other side has closed |
| `read_line()`      | waits for a line and returns it without `\n` / `\r\n`, or `nil` at the end; a line that is not UTF-8 is an error |
| `write(s)`         | sends the whole string                                                 |
| `write_bytes(v)`   | sends every byte                                                       |
| `local_addr()`     | this side's address                                                    |
| `peer_addr()`      | the other side's address                                               |
| `shutdown()`       | ends both directions: the other side reads the end of the stream       |
| `close()`          | closes the connection                                                  |

`max` must be greater than 0. One call returns at most 1 MiB, even with a
larger `max`, and often less than what the other side sent: read in a loop
until you have it all.

The three results of `try_read` are told apart with `nil` and `is_empty()`:

```fire
const data = stream.try_read(1024);

if data == nil {
    io:println("the other side closed");
} else if data.is_empty() {
    threads:yield();    // nothing yet
} else {
    io:println("got", data.len(), "bytes");
}
```

## `net:UdpSocket`

| Method                 | Result                                                          |
|------------------------|-----------------------------------------------------------------|
| `send_to(data, addr)`  | sends one packet (`data` is a string or a `vec` of `byte`); the bytes sent, `int` |
| `recv(max)`            | waits for a packet: a `net:Packet`, cut to `max` bytes          |
| `try_recv(max)`        | a waiting `net:Packet`, or `nil`                                |
| `local_addr()`         | the socket's address                                            |
| `close()`              | closes it                                                       |

`net:Packet` has `data` (`vec` of `byte`) and `addr` (the sender, string).

`max` must be greater than 0, and more than 65536 counts as 65536, which any UDP
packet fits in. What is past `max` bytes in a packet is lost: the next call
returns the next packet.

## Handles

Each socket is a handle: `close()` twice does nothing, and using it after
`close()` is an error (`net:TcpStream.write() called on a closed stream`).
A socket that is never closed stays open until the program ends.

## Example: an echo server and its client in one program

See [`examples/net_echo.fire`](../../examples/net_echo.fire): the server
runs in a thread made with `threads:spawn`, and both sides use `try_accept`
and `try_read` with `threads:yield()`.
