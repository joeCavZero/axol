//! The `net` module: addresses, TCP and UDP, on `std::net` only (no HTTP).
//!
//! Addresses are `"host:port"` strings (`"127.0.0.1:8080"`,
//! `"[::1]:80"`, `"localhost:0"`); port 0 picks a free port.
//!
//! Fire runs every green thread on one OS thread, so a blocking call
//! (`accept`, `read`, `read_line`, `recv`) stops the whole program until it
//! returns. Each wait has a `try_*` twin that puts the socket in
//! non-blocking mode for that call only and returns at once: `nil` (or an
//! empty vec) means "nothing yet". Loop on it with `threads:yield()` so the
//! other threads keep running.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{
    IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs,
    UdpSocket,
};
use std::time::Duration;

use fire::prelude::*;

use crate::standard::utils::*;

thread_local! {
    static LISTENERS: AxolHandles<TcpListener> = AxolHandles::new("listener");
    static STREAMS: AxolHandles<BufReader<TcpStream>> = AxolHandles::new("stream");
    static SOCKETS: AxolHandles<UdpSocket> = AxolHandles::new("socket");
}

/// The biggest UDP payload; `recv(max)` never needs more.
const MAX_DATAGRAM: usize = 65_536;

#[derive(Clone, Copy)]
struct Types {
    listener: FireHeapPtr,
    stream: FireHeapPtr,
    socket: FireHeapPtr,
    packet: FireHeapPtr,
}

type Method = fn(&mut FireNativeFunctionCallContext, Types) -> Result<FireBindedCell, FireError>;

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let types = Types {
        listener: new_type(fire, &mut module, "TcpListener", &[ID_FIELD]),
        stream: new_type(fire, &mut module, "TcpStream", &[ID_FIELD]),
        socket: new_type(fire, &mut module, "UdpSocket", &[ID_FIELD]),
        packet: new_type(fire, &mut module, "Packet", &["data", "addr"]),
    };

    let functions: [(&str, AxolNativeFunction); 4] = [
        ("resolve", resolve),
        ("is_ip", is_ip),
        ("is_ipv4", is_ipv4),
        ("is_ipv6", is_ipv6),
    ];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let constructors: [(&str, Method); 3] =
        [("connect", connect), ("listen", listen), ("bind", bind)];

    for (name, function) in constructors {
        match module.register_immutable_native_function(fire, name, move |ctx| function(ctx, types))
        {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    let listener_methods: [(&str, Method); 4] = [
        ("accept", listener_accept),
        ("try_accept", listener_try_accept),
        ("local_addr", listener_local_addr),
        ("close", listener_close),
    ];

    for (name, method) in listener_methods {
        add_method(fire, types.listener, name, move |ctx| method(ctx, types));
    }

    let stream_methods: [(&str, Method); 9] = [
        ("read", stream_read),
        ("try_read", stream_try_read),
        ("read_line", stream_read_line),
        ("write", stream_write),
        ("write_bytes", stream_write_bytes),
        ("local_addr", stream_local_addr),
        ("peer_addr", stream_peer_addr),
        ("shutdown", stream_shutdown),
        ("close", stream_close),
    ];

    for (name, method) in stream_methods {
        add_method(fire, types.stream, name, move |ctx| method(ctx, types));
    }

    let socket_methods: [(&str, Method); 5] = [
        ("send_to", socket_send_to),
        ("recv", socket_recv),
        ("try_recv", socket_try_recv),
        ("local_addr", socket_local_addr),
        ("close", socket_close),
    ];

    for (name, method) in socket_methods {
        add_method(fire, types.socket, name, move |ctx| method(ctx, types));
    }

    Ok(module)
}

fn net_error(name: &str, what: &str, e: io::Error) -> FireError {
    fail(format!("{name}() failed to {what}: {e}"))
}

fn is_would_block(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::WouldBlock
}

/// Every socket address `addr` resolves to.
fn socket_addrs(name: &str, addr: &str) -> Result<Vec<SocketAddr>, FireError> {
    match addr.to_socket_addrs() {
        Ok(addrs) => {
            let addrs: Vec<SocketAddr> = addrs.collect();

            if addrs.is_empty() {
                Err(fail(format!("{name}() '{addr}' resolved to no address")))
            } else {
                Ok(addrs)
            }
        }

        Err(e) => Err(fail(format!("{name}() failed to resolve '{addr}': {e}"))),
    }
}

fn addr_cell(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    addr: io::Result<SocketAddr>,
) -> Result<FireBindedCell, FireError> {
    match addr {
        Ok(addr) => Ok(string_cell(ctx, addr.to_string())),
        Err(e) => Err(net_error(name, "read the address", e)),
    }
}

// ======================
// Addresses
// ======================

/// `net:resolve(host)`: the IP addresses of `host`, as strings, without
/// duplicates. A host that does not resolve is an error.
fn resolve(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "net:resolve";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let host = match arg_string(ctx, name, 0) {
        Ok(host) => host,
        Err(e) => return Err(e),
    };

    let addrs = match (host.as_str(), 0).to_socket_addrs() {
        Ok(addrs) => addrs,
        Err(e) => return Err(fail(format!("{name}() failed to resolve '{host}': {e}"))),
    };

    let mut ips: Vec<String> = Vec::new();

    for addr in addrs {
        let ip = addr.ip().to_string();

        if !ips.contains(&ip) {
            ips.push(ip);
        }
    }

    Ok(string_vec_cell(ctx, ips))
}

fn ip_test(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    test: fn(&str) -> bool,
) -> Result<FireBindedCell, FireError> {
    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match arg_string(ctx, name, 0) {
        Ok(text) => Ok(bool_cell(test(&text))),
        Err(e) => Err(e),
    }
}

/// `net:is_ip(s)`: an IPv4 or IPv6 address (no port, no brackets).
fn is_ip(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    ip_test(ctx, "net:is_ip", |text| text.parse::<IpAddr>().is_ok())
}

fn is_ipv4(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    ip_test(ctx, "net:is_ipv4", |text| text.parse::<Ipv4Addr>().is_ok())
}

fn is_ipv6(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    ip_test(ctx, "net:is_ipv6", |text| text.parse::<Ipv6Addr>().is_ok())
}

// ======================
// Opening sockets
// ======================

fn new_stream(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    stream: TcpStream,
) -> Result<FireBindedCell, FireError> {
    let id = STREAMS.with(|streams| streams.insert(BufReader::new(stream)));

    new_handle_object(ctx, types.stream, id, vec![])
}

/// `net:connect(addr, timeout_ms?)`: a `net:TcpStream`. Each address `addr`
/// resolves to is tried in turn; with `timeout_ms`, each try gives up after
/// that many milliseconds.
fn connect(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:connect";

    match expect_args_range(ctx, name, 1, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let addr = match arg_string(ctx, name, 0) {
        Ok(addr) => addr,
        Err(e) => return Err(e),
    };

    let timeout = if ctx.args_len() > 1 {
        match arg_non_negative_int(ctx, name, 1) {
            Ok(0) => return Err(fail(format!("{name}() timeout_ms must be greater than 0"))),
            Ok(ms) => Some(Duration::from_millis(ms as u64)),
            Err(e) => return Err(e),
        }
    } else {
        None
    };

    let addrs = match socket_addrs(name, &addr) {
        Ok(addrs) => addrs,
        Err(e) => return Err(e),
    };

    let mut last_error = None;

    for socket_addr in addrs {
        let result = match timeout {
            Some(timeout) => TcpStream::connect_timeout(&socket_addr, timeout),
            None => TcpStream::connect(socket_addr),
        };

        match result {
            Ok(stream) => return new_stream(ctx, types, stream),
            Err(e) => last_error = Some(e),
        }
    }

    match last_error {
        Some(e) => Err(fail(format!("{name}() failed to connect to '{addr}': {e}"))),
        None => Err(fail(format!("{name}() failed to connect to '{addr}'"))),
    }
}

/// `net:listen(addr)`: a `net:TcpListener`.
fn listen(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:listen";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let addr = match arg_string(ctx, name, 0) {
        Ok(addr) => addr,
        Err(e) => return Err(e),
    };

    let listener = match TcpListener::bind(&addr) {
        Ok(listener) => listener,
        Err(e) => return Err(fail(format!("{name}() failed to listen on '{addr}': {e}"))),
    };

    let id = LISTENERS.with(|listeners| listeners.insert(listener));

    new_handle_object(ctx, types.listener, id, vec![])
}

/// `net:bind(addr)`: a `net:UdpSocket`.
fn bind(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:bind";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let addr = match arg_string(ctx, name, 0) {
        Ok(addr) => addr,
        Err(e) => return Err(e),
    };

    let socket = match UdpSocket::bind(&addr) {
        Ok(socket) => socket,
        Err(e) => return Err(fail(format!("{name}() failed to bind '{addr}': {e}"))),
    };

    let id = SOCKETS.with(|sockets| sockets.insert(socket));

    new_handle_object(ctx, types.socket, id, vec![])
}

// ======================
// net:TcpListener
// ======================

fn listener_id(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    name: &str,
) -> Result<u64, FireError> {
    match expect_method_args(ctx, name, 0) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    receiver_handle_id(ctx, name, "net:TcpListener", types.listener)
}

/// `l.accept()`: waits for a client and returns its `net:TcpStream`.
fn listener_accept(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:TcpListener.accept";

    let id = match listener_id(ctx, types, name) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let accepted = LISTENERS.with(|listeners| {
        listeners.with(id, name, |listener| match listener.accept() {
            Ok((stream, _)) => Ok(stream),
            Err(e) => Err(net_error(name, "accept", e)),
        })
    });

    match accepted {
        Ok(stream) => new_stream(ctx, types, stream),
        Err(e) => Err(e),
    }
}

/// `l.try_accept()`: a waiting client's `net:TcpStream`, or `nil`. Never
/// blocks.
fn listener_try_accept(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:TcpListener.try_accept";

    let id = match listener_id(ctx, types, name) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let accepted = LISTENERS.with(|listeners| {
        listeners.with(id, name, |listener| {
            match listener.set_nonblocking(true) {
                Ok(()) => {}
                Err(e) => return Err(net_error(name, "accept", e)),
            }

            let result = listener.accept();
            let restored = listener.set_nonblocking(false);

            let stream = match result {
                Ok((stream, _)) => stream,
                Err(e) if is_would_block(&e) => return Ok(None),
                Err(e) => return Err(net_error(name, "accept", e)),
            };

            match restored {
                Ok(()) => {}
                Err(e) => return Err(net_error(name, "accept", e)),
            }

            // On some systems an accepted socket inherits the listener's
            // non-blocking mode.
            match stream.set_nonblocking(false) {
                Ok(()) => Ok(Some(stream)),
                Err(e) => Err(net_error(name, "accept", e)),
            }
        })
    });

    match accepted {
        Ok(Some(stream)) => new_stream(ctx, types, stream),
        Ok(None) => nil(),
        Err(e) => Err(e),
    }
}

/// `l.local_addr()`: the address it listens on (with the real port when
/// it listened on port 0).
fn listener_local_addr(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:TcpListener.local_addr";

    let id = match listener_id(ctx, types, name) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let addr =
        LISTENERS.with(|listeners| listeners.with(id, name, |listener| Ok(listener.local_addr())));

    match addr {
        Ok(addr) => addr_cell(ctx, name, addr),
        Err(e) => Err(e),
    }
}

/// `l.close()`: stops listening. Closing twice does nothing.
fn listener_close(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:TcpListener.close";

    match listener_id(ctx, types, name) {
        Ok(id) => {
            LISTENERS.with(|listeners| drop(listeners.close(id)));
            nil()
        }

        Err(e) => Err(e),
    }
}

// ======================
// net:TcpStream
// ======================

fn stream_id(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    name: &str,
    arity: usize,
) -> Result<u64, FireError> {
    match expect_method_args(ctx, name, arity) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    receiver_handle_id(ctx, name, "net:TcpStream", types.stream)
}

/// The `max` argument of a read.
fn max_arg(ctx: &FireNativeFunctionCallContext, name: &str) -> Result<usize, FireError> {
    match arg_non_negative_int(ctx, name, 1) {
        Ok(0) => Err(fail(format!("{name}() max must be greater than 0"))),
        Ok(max) => Ok(max),
        Err(e) => Err(e),
    }
}

/// `s.read(max)`: waits for data and returns up to `max` bytes, or `nil`
/// once the other side has closed.
fn stream_read(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:TcpStream.read";

    let id = match stream_id(ctx, types, name, 1) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let max = match max_arg(ctx, name) {
        Ok(max) => max,
        Err(e) => return Err(e),
    };

    let data = STREAMS.with(|streams| {
        streams.with(id, name, |reader| {
            let mut buffer = vec![0u8; max.min(1 << 20)];

            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => return Ok(None),

                    Ok(n) => {
                        buffer.truncate(n);
                        return Ok(Some(buffer));
                    }

                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(net_error(name, "read", e)),
                }
            }
        })
    });

    match data {
        Ok(Some(data)) => Ok(bytes_cell(ctx, &data)),
        Ok(None) => nil(),
        Err(e) => Err(e),
    }
}

/// `s.try_read(max)`: up to `max` bytes that already arrived, an empty vec
/// if none did yet, or `nil` once the other side has closed. Never blocks.
fn stream_try_read(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:TcpStream.try_read";

    let id = match stream_id(ctx, types, name, 1) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let max = match max_arg(ctx, name) {
        Ok(max) => max,
        Err(e) => return Err(e),
    };

    let data = STREAMS.with(|streams| {
        streams.with(id, name, |reader| {
            let mut buffer = vec![0u8; max.min(1 << 20)];

            // Data already buffered by `read_line` comes first.
            if !reader.buffer().is_empty() {
                return match reader.read(&mut buffer) {
                    Ok(n) => {
                        buffer.truncate(n);
                        Ok(Some(buffer))
                    }

                    Err(e) => Err(net_error(name, "read", e)),
                };
            }

            match reader.get_ref().set_nonblocking(true) {
                Ok(()) => {}
                Err(e) => return Err(net_error(name, "read", e)),
            }

            let result = reader.get_mut().read(&mut buffer);
            let restored = reader.get_ref().set_nonblocking(false);

            let data = match result {
                Ok(0) => None,

                Ok(n) => {
                    buffer.truncate(n);
                    Some(buffer)
                }

                Err(e) if is_would_block(&e) || e.kind() == io::ErrorKind::Interrupted => {
                    Some(Vec::new())
                }
                Err(e) => return Err(net_error(name, "read", e)),
            };

            match restored {
                Ok(()) => Ok(data),
                Err(e) => Err(net_error(name, "read", e)),
            }
        })
    });

    match data {
        Ok(Some(data)) => Ok(bytes_cell(ctx, &data)),
        Ok(None) => nil(),
        Err(e) => Err(e),
    }
}

/// `s.read_line()`: waits for a line and returns it without `\n` /
/// `\r\n`, or `nil` once the other side has closed.
fn stream_read_line(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:TcpStream.read_line";

    let id = match stream_id(ctx, types, name, 0) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let line = STREAMS.with(|streams| {
        streams.with(id, name, |reader| {
            let mut bytes = Vec::new();

            match reader.read_until(b'\n', &mut bytes) {
                Ok(0) => return Ok(None),
                Ok(_) => {}
                Err(e) => return Err(net_error(name, "read", e)),
            }

            if bytes.ends_with(b"\n") {
                bytes.pop();

                if bytes.ends_with(b"\r") {
                    bytes.pop();
                }
            }

            match String::from_utf8(bytes) {
                Ok(line) => Ok(Some(line)),
                Err(_) => Err(fail(format!(
                    "{name}() received a line that is not valid UTF-8: use read(max)"
                ))),
            }
        })
    });

    match line {
        Ok(line) => Ok(optional_string_cell(ctx, line)),
        Err(e) => Err(e),
    }
}

fn stream_put(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    name: &str,
    as_bytes: bool,
) -> Result<FireBindedCell, FireError> {
    let id = match stream_id(ctx, types, name, 1) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let data = if as_bytes {
        match arg_bytes(ctx, name, 1) {
            Ok(bytes) => bytes,
            Err(e) => return Err(e),
        }
    } else {
        match arg_string(ctx, name, 1) {
            Ok(text) => text.into_bytes(),
            Err(e) => return Err(e),
        }
    };

    let result = STREAMS.with(|streams| {
        streams.with(id, name, |reader| {
            let stream = reader.get_mut();

            match stream.write_all(&data).and_then(|()| stream.flush()) {
                Ok(()) => Ok(()),
                Err(e) => Err(net_error(name, "write", e)),
            }
        })
    });

    match result {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `s.write(s)`: sends the whole string.
fn stream_write(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    stream_put(ctx, types, "net:TcpStream.write", false)
}

/// `s.write_bytes(v)`: sends every byte.
fn stream_write_bytes(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    stream_put(ctx, types, "net:TcpStream.write_bytes", true)
}

fn stream_addr(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    name: &str,
    peer: bool,
) -> Result<FireBindedCell, FireError> {
    let id = match stream_id(ctx, types, name, 0) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let addr = STREAMS.with(|streams| {
        streams.with(id, name, |reader| {
            Ok(if peer {
                reader.get_ref().peer_addr()
            } else {
                reader.get_ref().local_addr()
            })
        })
    });

    match addr {
        Ok(addr) => addr_cell(ctx, name, addr),
        Err(e) => Err(e),
    }
}

/// `s.local_addr()`.
fn stream_local_addr(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    stream_addr(ctx, types, "net:TcpStream.local_addr", false)
}

/// `s.peer_addr()`: the address of the other side.
fn stream_peer_addr(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    stream_addr(ctx, types, "net:TcpStream.peer_addr", true)
}

/// `s.shutdown()`: ends both directions; the other side reads the end of
/// the stream. The handle stays open until `close()`.
fn stream_shutdown(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:TcpStream.shutdown";

    let id = match stream_id(ctx, types, name, 0) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let result = STREAMS.with(|streams| {
        streams.with(id, name, |reader| {
            match reader.get_ref().shutdown(Shutdown::Both) {
                Ok(()) => Ok(()),
                // The other side may have closed first.
                Err(e) if e.kind() == io::ErrorKind::NotConnected => Ok(()),
                Err(e) => Err(net_error(name, "shut down", e)),
            }
        })
    });

    match result {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `s.close()`: closes the connection. Closing twice does nothing.
fn stream_close(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:TcpStream.close";

    match stream_id(ctx, types, name, 0) {
        Ok(id) => {
            STREAMS.with(|streams| drop(streams.close(id)));
            nil()
        }

        Err(e) => Err(e),
    }
}

// ======================
// net:UdpSocket
// ======================

fn socket_id(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    name: &str,
    arity: usize,
) -> Result<u64, FireError> {
    match expect_method_args(ctx, name, arity) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    receiver_handle_id(ctx, name, "net:UdpSocket", types.socket)
}

/// `u.send_to(data, addr)`: sends one packet (`data` is a string or a vec
/// of byte) and returns the bytes sent.
fn socket_send_to(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:UdpSocket.send_to";

    let id = match socket_id(ctx, types, name, 2) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let data = match string_of(ctx, &arg(ctx, 1)) {
        Some(text) => text.into_bytes(),

        None => match arg_bytes(ctx, name, 1) {
            Ok(bytes) => bytes,
            Err(_) => return Err(arg_error(ctx, name, 1, "a string or a vec of byte")),
        },
    };

    let addr = match arg_string(ctx, name, 2) {
        Ok(addr) => addr,
        Err(e) => return Err(e),
    };

    let target = match socket_addrs(name, &addr) {
        Ok(addrs) => addrs[0],
        Err(e) => return Err(e),
    };

    let sent = SOCKETS.with(|sockets| {
        sockets.with(id, name, |socket| match socket.send_to(&data, target) {
            Ok(sent) => Ok(sent),
            Err(e) => Err(fail(format!("{name}() failed to send to '{addr}': {e}"))),
        })
    });

    match sent {
        Ok(sent) => Ok(int_cell(usize_to_int(sent))),
        Err(e) => Err(e),
    }
}

fn packet(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    data: &[u8],
    from: SocketAddr,
) -> Result<FireBindedCell, FireError> {
    let data = bytes_cell(ctx, data);
    let addr = string_cell(ctx, from.to_string());

    new_typed_object(ctx, types.packet, vec![("data", data), ("addr", addr)])
}

fn receive(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    name: &str,
    blocking: bool,
) -> Result<FireBindedCell, FireError> {
    let id = match socket_id(ctx, types, name, 1) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let max = match max_arg(ctx, name) {
        Ok(max) => max.min(MAX_DATAGRAM),
        Err(e) => return Err(e),
    };

    let received = SOCKETS.with(|sockets| {
        sockets.with(id, name, |socket| {
            // The whole packet: Windows gives an error for one that does not fit.
            let mut buffer = vec![0u8; MAX_DATAGRAM];

            if !blocking {
                match socket.set_nonblocking(true) {
                    Ok(()) => {}
                    Err(e) => return Err(net_error(name, "receive", e)),
                }
            }

            let result = socket.recv_from(&mut buffer);

            if !blocking {
                match socket.set_nonblocking(false) {
                    Ok(()) => {}
                    Err(e) => return Err(net_error(name, "receive", e)),
                }
            }

            match result {
                Ok((n, from)) => {
                    buffer.truncate(n.min(max));
                    Ok(Some((buffer, from)))
                }

                Err(e) if !blocking && is_would_block(&e) => Ok(None),
                Err(e) => Err(net_error(name, "receive", e)),
            }
        })
    });

    match received {
        Ok(Some((data, from))) => packet(ctx, types, &data, from),
        Ok(None) => nil(),
        Err(e) => Err(e),
    }
}

/// `u.recv(max)`: waits for a packet and returns a `net:Packet` (`data`,
/// `addr`). A packet longer than `max` is cut to `max` bytes.
fn socket_recv(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    receive(ctx, types, "net:UdpSocket.recv", true)
}

/// `u.try_recv(max)`: a waiting `net:Packet`, or `nil`. Never blocks.
fn socket_try_recv(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    receive(ctx, types, "net:UdpSocket.try_recv", false)
}

/// `u.local_addr()`.
fn socket_local_addr(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:UdpSocket.local_addr";

    let id = match socket_id(ctx, types, name, 0) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let addr = SOCKETS.with(|sockets| sockets.with(id, name, |socket| Ok(socket.local_addr())));

    match addr {
        Ok(addr) => addr_cell(ctx, name, addr),
        Err(e) => Err(e),
    }
}

/// `u.close()`. Closing twice does nothing.
fn socket_close(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "net:UdpSocket.close";

    match socket_id(ctx, types, name, 0) {
        Ok(id) => {
            SOCKETS.with(|sockets| drop(sockets.close(id)));
            nil()
        }

        Err(e) => Err(e),
    }
}
