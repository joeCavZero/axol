//! `channels:Channel`. Threads interleave, and which of those waiting wakes is
//! not defined: these tests only depend on what is.

mod common;

use common::*;

/// No program here takes a second. One that waits forever fails the test.
const SECONDS: u64 = 20;

const HEAD: &str =
    "import(\"io\") as io;\nimport(\"threads\") as threads;\nimport(\"channels\") as channels;\n";

fn source(declarations: &str, body: &str) -> String {
    format!("{HEAD}{declarations}\nfunc main() {{\n{body}\n}}\n")
}

fn ok(name: &str, declarations: &str, body: &str) -> String {
    run_ok_with_timeout(name, &source(declarations, body), SECONDS)
}

/// The program fails with this error, whose message is the whole first line.
fn fails(name: &str, declarations: &str, body: &str, expected: &str) {
    let output = run_source_with_timeout(name, &source(declarations, body), SECONDS);

    assert_failure(&output);
    assert_eq!(output.status.code(), Some(1));

    let error = stderr(&output);

    assert!(
        error.starts_with(&format!("error: {expected}\n")),
        "{body}\n{error}"
    );
}

const DEADLOCK: &str =
    "invalid state: deadlock: every thread is waiting and none can wake the others";

const COLLECT: &str = "
func collect(c) {
    const all = [];
    loop {
        const x = c.receive();
        if x == nil { break; }
        all.push(x);
    }
    return all;
}
";

#[test]
fn producer_and_consumer() {
    let out = ok(
        "channels-producer",
        &format!(
            "{COLLECT}\nfunc produce(c, n) {{\n    for (var i = 0; i < n; i++) {{ c.send(i * i); }}\n    c.close();\n}}\n"
        ),
        r#"
        const c = channels:new();
        threads:spawn(produce, c, 100);
        const all = collect(c);
        io:println(all.len(), all.slice(0, 5), all.last());
        "#,
    );

    assert_eq!(out, "100 [0, 1, 4, 9, 16] 9801\n");
}

#[test]
fn receive_waits_for_the_item() {
    let out = ok(
        "channels-wait",
        "func consume(c) { return c.receive(); }",
        r#"
        const c = channels:new();
        const t = threads:spawn(consume, c);
        threads:sleep(20);
        io:println(t.state(), t.get("nothing yet"));

        c.send([1, "a"]);
        io:println(t.join(), c.len());
        "#,
    );

    assert_eq!(out, "waiting nothing yet\n[1, \"a\"] 0\n");
}

#[test]
fn each_item_goes_to_one_consumer() {
    let out = ok(
        "channels-two-consumers",
        COLLECT,
        r#"
        const c = channels:new();
        const a = threads:spawn(collect, c);
        const b = threads:spawn(collect, c);
        threads:sleep(5);

        for (var i = 0; i < 200; i++) {
            c.send(i);
            if i % 10 == 0 { threads:yield(); }
        }
        c.close();

        const all = a.join().concat(b.join());
        all.sort();

        for (var i = 0; i < 200; i++) { if all[i] != i { throw("wrong item"); } }
        io:println(all.len());
        "#,
    );

    assert_eq!(out, "200\n");
}

/// Many threads on both sides, more consumers than items at times.
#[test]
fn many_producers_and_consumers() {
    let out = ok(
        "channels-many",
        &format!(
            "{COLLECT}\nfunc produce(c, from) {{ for (var i = 0; i < 20; i++) {{ c.send(from + i); threads:yield(); }} }}\n"
        ),
        r#"
        const c = channels:new();
        const consumers = [];
        const producers = [];
        for (var i = 0; i < 15; i++) { consumers.push(threads:spawn(collect, c)); }
        for (var i = 0; i < 10; i++) { producers.push(threads:spawn(produce, c, i * 20)); }
        for (var i = 0; i < 10; i++) { producers[i].join(); }
        c.close();

        var all = [];
        for (var i = 0; i < 15; i++) { all = all.concat(consumers[i].join()); }
        all.sort();
        for (var i = 0; i < 200; i++) { if all[i] != i { throw("wrong item"); } }
        io:println(all.len());
        "#,
    );

    assert_eq!(out, "200\n");
}

#[test]
fn close_wakes_everyone() {
    let out = ok(
        "channels-close",
        "func consume(c) { return c.receive(); }",
        r#"
        const c = channels:new();
        const all = [];
        for (var i = 0; i < 5; i++) { all.push(threads:spawn(consume, c)); }
        threads:sleep(10);
        for (var i = 0; i < 5; i++) { if all[i].state() != "waiting" { throw("not waiting"); } }

        c.close();
        c.close();
        for (var i = 0; i < 5; i++) { io:print(all[i].join(), ""); }
        io:println(c.is_closed());
        "#,
    );

    assert_eq!(out, "nil nil nil nil nil true\n");
}

#[test]
fn what_was_sent_before_closing_is_received() {
    let out = ok(
        "channels-after-close",
        "",
        r#"
        const c = channels:new();
        io:println(c, c.is_closed(), c.len(), c is channels:Channel);
        c.send(1);
        c.send(false);
        io:println(c);
        c.close();
        io:println(c, c.is_closed(), c.len());
        io:println(c.receive(), c.receive(), c.receive(), c.receive(), c.try_receive());
        "#,
    );

    assert_eq!(
        out,
        "channels:Channel (0 waiting, open) false 0 true\n\
         channels:Channel (2 waiting, open)\n\
         channels:Channel (2 waiting, closed) true 2\n\
         1 false nil nil nil\n"
    );
}

#[test]
fn try_receive_never_waits() {
    let out = ok(
        "channels-try",
        "",
        r#"
        const c = channels:new();
        io:println(c.try_receive());
        c.send("a");
        c.send("b");
        io:println(c.try_receive(), c.try_receive(), c.try_receive());
        "#,
    );

    assert_eq!(out, "nil\na b nil\n");
}

#[test]
fn a_receive_without_a_producer_is_a_deadlock() {
    fails(
        "channels-deadlock",
        "",
        "io:println(\"before\"); channels:new().receive(); io:println(\"after\");",
        DEADLOCK,
    );

    // Several threads, and one that waits for another thread.
    fails(
        "channels-deadlock-many",
        COLLECT,
        "const c = channels:new(); threads:spawn(collect, c); threads:spawn(collect, c).join();",
        DEADLOCK,
    );

    // The producer fails, and nobody closes the channel.
    fails(
        "channels-deadlock-failed",
        "func produce(c) { c.send(1); throw(\"broken\"); }",
        "const c = channels:new(); threads:spawn(produce, c); c.receive(); c.receive();",
        DEADLOCK,
    );
}

#[test]
fn a_sleeping_thread_is_not_a_deadlock() {
    let out = ok(
        "channels-sleeping",
        "func produce(c) { threads:sleep(50); c.send(\"late\"); }",
        "const c = channels:new(); threads:spawn(produce, c); io:println(c.receive());",
    );

    assert_eq!(out, "late\n");
}

#[test]
fn receive_can_not_wait_inside_a_native_call() {
    let expected = "channels:Channel.receive() can't wait inside a function called by a method, such as v.transform(f): no other thread runs until the method returns";

    fails(
        "channels-transform",
        "func produce(c) { threads:sleep(1000); c.send(1); }",
        "const c = channels:new(); threads:spawn(produce, c); [c].transform(func(c) { return c.receive(); });",
        expected,
    );

    // Without having to wait, it works.
    let out = ok(
        "channels-transform-ready",
        "",
        r#"
        const c = channels:new();
        c.send(1);
        c.close();
        io:println([c, c].transform(func(c) { return c.receive(); }));
        "#,
    );

    assert_eq!(out, "[1, nil]\n");
}

#[test]
fn errors() {
    for (body, expected) in [
        (
            "channels:new().send(nil);",
            "channels:Channel.send() can't send nil: it is what receive() gives when the channel is closed",
        ),
        (
            "const c = channels:new(); c.close(); c.send(1);",
            "channels:Channel.send() called on a closed channel",
        ),
        (
            "channels:new().send();",
            "channels:Channel.send() expected 1 argument, got 0",
        ),
        (
            "channels:new().receive(1);",
            "channels:Channel.receive() takes no arguments",
        ),
        ("channels:new(1);", "channels:new() takes no arguments"),
        (
            "channels:new().freeze().send(1);",
            "channels:Channel.send() called on a frozen channel",
        ),
        (
            "channels:new().freeze().receive();",
            "channels:Channel.receive() called on a frozen channel",
        ),
        (
            "channels:new().freeze().close();",
            "channels:Channel.close() called on a frozen channel",
        ),
    ] {
        fails("channels-errors", "", body, expected);
    }
}

/// `send` wakes one thread. If that one does not get to run, another has to take
/// the item. No thread runs between the two inside `transform`.
#[test]
fn an_item_is_not_lost_with_the_thread_it_woke() {
    for stop in ["cancel", "pause"] {
        let out = ok(
            &format!("channels-{stop}"),
            &format!(
                r#"
func consume(c) {{ return c.receive(); }}

func send_and_stop(t, c, all) {{
    c.send("item");
    var stopped = 0;

    for (var i = 0; i < 2; i++) {{
        if all[i].state() == "running" && stopped == 0 {{ all[i].{stop}(); stopped = i + 1; }}
    }}

    return stopped - 1;
}}
"#
            ),
            r#"
        const c = channels:new();
        const all = [threads:spawn(consume, c), threads:spawn(consume, c)];
        while all[0].state() != "waiting" || all[1].state() != "waiting" { threads:yield(); }

        const stopped = [nil].transform(send_and_stop, c, all)[0];
        io:println(stopped >= 0, all[1 - stopped].join());
        "#,
        );

        assert_eq!(out, "true item\n", "{stop}");
    }
}

/// A module's threads go on after its import, like the ones of the main file.
#[test]
fn threads_of_an_imported_module_use_channels() {
    let worker = format!(
        "{}\nvar jobs = _channels:new();\nvar results = _channels:new();\n\
         func _work() {{ loop {{ const n = jobs.receive(); if n == nil {{ break; }} results.send(n * 2); }} results.close(); }}\n\
         var _worker = _threads:spawn(_work);\n\
         func _wait() {{ _threads:sleep(1); return 1; }}\n\
         var _init = _threads:spawn(_wait).join();\n",
        "import(\"threads\") as _threads;\nimport(\"channels\") as _channels;"
    );

    let out = project_ok(
        "channels-module",
        &[
            ("src/worker.fire", &worker),
            // Imported by another module, whose initializers run apart too.
            (
                "src/middle.fire",
                "import(\"/worker\") as worker;\nvar name = \"middle\";\n",
            ),
            (
                "src/main.fire",
                "import(\"io\") as io;\nimport(\"/middle\") as middle;\nimport(\"/worker\") as worker;\n\
                 func main() {\n    worker:jobs.send(1);\n    worker:jobs.send(2);\n    worker:jobs.close();\n\
                     loop { const n = worker:results.receive(); if n == nil { break; } io:println(middle:name, n); }\n}\n",
            ),
        ],
    );

    assert_eq!(out, "middle 2\nmiddle 4\n");
}
