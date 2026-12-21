//! Only `127.0.0.1` and port 0: no external network. Every program runs
//! with a timeout, so a blocking bug fails the test instead of hanging.

mod common;

use common::*;

const TIMEOUT: u64 = 10;

fn net_ok(name: &str, body: &str) -> String {
    run_ok_with_timeout(
        name,
        &program(&["io", "net", "strings", "threads"], body),
        TIMEOUT,
    )
}

fn net_err(name: &str, body: &str) -> String {
    let output = run_source_with_timeout(
        name,
        &program(&["io", "net", "strings", "threads"], body),
        TIMEOUT,
    );

    assert_failure(&output);

    stderr(&output)
}

#[test]
fn tcp_sequential() {
    let out = net_ok(
        "net_tcp_sequential",
        r#"
        const listener = net:listen("127.0.0.1:0");
        const client = net:connect(listener.local_addr());
        const server = listener.accept();

        io:println(client is net:TcpStream, listener is net:TcpListener);
        io:println(client.peer_addr() == listener.local_addr(), server.peer_addr() == client.local_addr());

        client.write("hello\r\n");
        io:println(server.read_line());
        server.write("back\n");
        io:println(client.read_line());

        client.write_bytes([1b, 2b, 3b]);
        io:println(server.read(10));

        client.close();
        io:println(server.read(10), server.read_line());

        server.close();
        listener.close();
        "#,
    );

    assert_eq!(
        out,
        "true true\ntrue true\nhello\nback\n[1, 2, 3]\nnil nil\n"
    );
}

#[test]
fn try_variants_never_block() {
    let out = net_ok(
        "net_try",
        r#"
        const listener = net:listen("127.0.0.1:0");
        io:println(listener.try_accept());

        const client = net:connect(listener.local_addr());
        var server = listener.try_accept();

        while server == nil {
            threads:yield();
            server = listener.try_accept();
        }

        io:println(server.try_read(16));

        client.write("x");
        var data = server.try_read(16);

        while strings:from_bytes(data) == "" {
            data = server.try_read(16);
        }

        io:println(data);

        client.shutdown();
        client.close();

        var after = server.try_read(16);

        while after != nil {
            after = server.try_read(16);
        }

        io:println(after);
        "#,
    );

    assert_eq!(out, "nil\n[]\n[120]\nnil\n");
}

#[test]
fn echo_with_green_threads_finishes() {
    let source = std::fs::read_to_string(examples_dir().join("net_echo.fire")).unwrap();
    let out = run_ok_with_timeout("net_echo", &source, TIMEOUT);

    assert_eq!(out, "echo: hello\necho: fire\nserver done\n");
}

#[test]
fn connect_to_a_closed_port_fails() {
    // Take a free port, then close it so nothing listens there.
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };

    let err = net_err(
        "net_refused",
        &format!(r#"net:connect("127.0.0.1:{port}");"#),
    );

    assert!(
        err.contains(&format!(
            "net:connect() failed to connect to '127.0.0.1:{port}':"
        )),
        "{err}"
    );
}

#[test]
fn connect_with_timeout() {
    let out = net_ok(
        "net_connect_timeout",
        r#"
        const listener = net:listen("127.0.0.1:0");
        const client = net:connect(listener.local_addr(), 1000);
        io:println(client is net:TcpStream);
        "#,
    );

    assert_eq!(out, "true\n");

    let err = net_err("net_connect_zero", r#"net:connect("127.0.0.1:1", 0);"#);
    assert!(
        err.contains("net:connect() timeout_ms must be greater than 0"),
        "{err}"
    );
}

#[test]
fn udp() {
    let out = net_ok(
        "net_udp",
        r#"
        const a = net:bind("127.0.0.1:0");
        const b = net:bind("127.0.0.1:0");

        io:println(b.try_recv(64), a is net:UdpSocket);
        io:println(a.send_to("ping", b.local_addr()), a.send_to([1b, 2b], b.local_addr()));

        const first = b.recv(64);
        io:println(strings:from_bytes(first.data), first.addr == a.local_addr(), first is net:Packet);

        var second = b.try_recv(1);

        while second == nil {
            second = b.try_recv(1);
        }

        io:println(second.data);
        "#,
    );

    assert_eq!(out, "nil true\n4 2\nping true true\n[1]\n");
}

#[test]
fn ip_checks_and_resolve() {
    let out = net_ok(
        "net_ip",
        r#"
        io:println(net:is_ip("127.0.0.1"), net:is_ip("::1"), net:is_ip("localhost"), net:is_ip("1.2.3.4:80"));
        io:println(net:is_ipv4("10.0.0.1"), net:is_ipv4("::1"), net:is_ipv6("::1"), net:is_ipv6("[::1]"));

        var local = false;

        for each ip in net:resolve("localhost") {
            if ip == "127.0.0.1" || ip == "::1" {
                local = true;
            }
        }

        io:println(local);
        "#,
    );

    assert_eq!(out, "true true false false\ntrue false true false\ntrue\n");
}

#[test]
fn use_after_close_is_an_error() {
    let err = net_err(
        "net_closed",
        r#"
        const listener = net:listen("127.0.0.1:0");
        const client = net:connect(listener.local_addr());
        client.close();
        client.close();
        client.write("x");
        "#,
    );

    assert!(
        err.contains("net:TcpStream.write() called on a closed stream"),
        "{err}"
    );
}

#[test]
fn wrong_arity_names_the_method() {
    let err = net_err(
        "net_arity",
        r#"
        const socket = net:bind("127.0.0.1:0");
        socket.recv();
        "#,
    );

    assert!(
        err.contains("net:UdpSocket.recv() expected 1 argument, got 0"),
        "{err}"
    );
}
