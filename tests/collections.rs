//! `collections:Set`, `Deque`, `PriorityQueue` and `SortedMap`.

mod common;

use std::time::Duration;

use axol::execute::{
    AxolEnvironment, AxolRunOptions, AxolTarget, execute_with_env, load_and_init, prepare,
};
use axol::standard::import::AxolImporter;
use fire::prelude::*;

use common::*;

fn ok(name: &str, body: &str) -> String {
    run_ok(name, &program(&["io", "collections"], body))
}

/// Runs each `(body, expected error)` in a program of its own.
fn check_errors(name: &str, cases: &[(&str, &str)]) {
    for (body, expected) in cases {
        let error = run_err(name, &program(&["io", "collections"], body));

        assert!(
            error.starts_with(&format!("error: {expected}\n")),
            "{body}\n{error}"
        );
    }
}

// ======================
// Set
// ======================

#[test]
fn set_keeps_one_of_each_in_the_order_they_came() {
    let out = ok(
        "set-basic",
        r#"
        const s = collections:set();
        io:println(s.is_empty(), s.len(), s.values());
        io:println(s.add("b"), s.add("a"), s.add("b"), s.add(1), s.add(1u), s.add(1b), s.add(true));
        io:println(s.values(), s.len(), s.is_empty());
        io:println(s.has("a"), s.has("c"), s.has(1), s.has(2), s.has(true), s.has(false));
        io:println(s.remove("b"), s.remove("b"), s.values());
        s.add("b");
        io:println(s.values());

        const values = s.values();
        values.push("not in the set");
        io:println(s.len());

        s.clear();
        io:println(s, s.len());
        io:println(collections:set([3, 1, 3, 2, 1]).values());
        "#,
    );

    assert_eq!(
        out,
        "true 0 []\n\
         true true false true true true true\n\
         [\"b\", \"a\", 1, 1, 1, true] 6 false\n\
         true false true false true false\n\
         true false [\"a\", 1, 1, 1, true]\n\
         [\"a\", 1, 1, 1, true, \"b\"]\n\
         6\n\
         collections:Set [] 0\n\
         [3, 1, 2]\n"
    );
}

#[test]
fn set_operations() {
    let out = ok(
        "set-operations",
        r#"
        const a = collections:set([1, 2, 3]);
        const b = collections:set([4, 3, 2]);
        const none = collections:set();

        io:println(a.union(b), b.union(a));
        io:println(a.intersection(b), b.intersection(a));
        io:println(a.difference(b), b.difference(a));
        io:println(a.is_subset(b), a.is_subset(a), none.is_subset(a), a.is_subset(a.union(b)));
        io:println(a.is_superset(b), a.is_superset(a), a.is_superset(none), a.union(b).is_superset(b));
        io:println(a.is_disjoint(b), a.is_disjoint(none), a.is_disjoint(b.difference(a)));

        const c = a.copy();
        c.add(9);
        io:println(a, c, a, b);
        io:println(a == a, a == a.copy());
        "#,
    );

    assert_eq!(
        out,
        "collections:Set [1, 2, 3, 4] collections:Set [4, 3, 2, 1]\n\
         collections:Set [2, 3] collections:Set [3, 2]\n\
         collections:Set [1] collections:Set [4]\n\
         false true true true\n\
         false true true true\n\
         false true true\n\
         collections:Set [1, 2, 3] collections:Set [1, 2, 3, 9] collections:Set [1, 2, 3] collections:Set [4, 3, 2]\n\
         true false\n"
    );
}

#[test]
fn set_refuses_what_is_not_a_key() {
    check_errors(
        "set-errors",
        &[
            (
                "type T { var x; } collections:set().add(T:{x = 1});",
                "collections:Set.add() expected int, uint, byte, bool or string as argument 1, got object: objects are compared by identity, use a key such as an id",
            ),
            (
                "collections:set().add(1.5);",
                "collections:Set.add() expected int, uint, byte, bool or string as argument 1, got f32",
            ),
            (
                "collections:set().has(nil);",
                "collections:Set.has() expected int, uint, byte, bool or string as argument 1, got nil",
            ),
            (
                "collections:set().remove([1]);",
                "collections:Set.remove() expected int, uint, byte, bool or string as argument 1, got vec",
            ),
            (
                "collections:set([1, 2.5]);",
                "collections:set() expected a vec of int, uint, byte, bool or string as argument 1, but item 1 is f32",
            ),
            (
                "collections:set(\"abc\");",
                "collections:set() expected a vec as argument 1, got string",
            ),
            (
                "collections:set([], 1);",
                "collections:set() expected 0 to 1 arguments, got 2",
            ),
            (
                "collections:set().union([1]);",
                "collections:Set.union() expected a collections:Set as argument 1, got vec",
            ),
            (
                "collections:set().is_subset(collections:deque());",
                "collections:Set.is_subset() expected a collections:Set as argument 1, got object",
            ),
            (
                "collections:set().add();",
                "collections:Set.add() expected 1 argument, got 0",
            ),
            (
                "collections:set().len(1);",
                "collections:Set.len() takes no arguments",
            ),
        ],
    );
}

// ======================
// Deque
// ======================

#[test]
fn deque_works_at_both_ends() {
    let out = ok(
        "deque-basic",
        r#"
        const d = collections:deque();
        io:println(d.is_empty(), d.len(), d.pop_front(), d.pop_back(), d.front(), d.back());

        d.push_back(2);
        d.push_back(3);
        d.push_front(1);
        io:println(d, d.len(), d.is_empty(), d.front(), d.back());
        io:println(d.get(0), d.get(1), d.get(2));
        io:println(d.pop_front(), d.pop_back(), d.values());

        const values = d.values();
        values.push(9);
        io:println(d.len());

        d.clear();
        io:println(d, d.pop_back());
        d.push_front("a");
        io:println(d);

        const items = [1, 2, 3];
        const from = collections:deque(items);
        from.pop_front();
        from.push_back(4);
        io:println(from, items);

        const nils = collections:deque([nil]);
        io:println(nils.is_empty(), nils.pop_front(), nils.is_empty());
        "#,
    );

    assert_eq!(
        out,
        "true 0 nil nil nil nil\n\
         collections:Deque [1, 2, 3] 3 false 1 3\n\
         1 2 3\n\
         1 3 [2]\n\
         1\n\
         collections:Deque [] nil\n\
         collections:Deque [\"a\"]\n\
         collections:Deque [2, 3, 4] [1, 2, 3]\n\
         false nil true\n"
    );
}

/// Alternating ends makes the buffer wrap around each time it has to grow.
#[test]
fn deque_grows_and_keeps_the_order() {
    let out = run_ok(
        "deque-grow",
        &program(
            &["io", "strings", "collections"],
            r#"
        const d = collections:deque();
        const expected = [];

        for (var i = 0; i < 200; i++) {
            d.push_back(i);
            expected.push(i);
            d.push_front(0 - i);
            expected.insert(0, 0 - i);

            if i % 3 == 0 {
                if d.pop_front() != expected.remove(0) { throw("front"); }
                if d.pop_back() != expected.pop() { throw("back"); }
            }

            for (var at = 0; at < expected.len(); at += 7) {
                if d.get(at) != expected[at] { throw("item"); }
            }
        }

        if d.len() != expected.len() { throw("len"); }
        if d.values().transform(strings:from).join(",") != expected.transform(strings:from).join(",") { throw("values"); }
        io:println(d.len(), d.front(), d.back());

        while !d.is_empty() { d.pop_front(); }
        for (var i = 0; i < 5; i++) { d.push_front(i); }
        io:println(d);
        "#,
        ),
    );

    assert_eq!(out, "266 -199 199\ncollections:Deque [4, 3, 2, 1, 0]\n");
}

#[test]
fn deque_errors() {
    check_errors(
        "deque-errors",
        &[
            (
                "collections:deque([1]).get(1);",
                "collections:Deque.get() index 1 is out of range for a deque of 1 items",
            ),
            (
                "collections:deque([1]).get(-1);",
                "collections:Deque.get() expected a non-negative int as argument 1, got -1",
            ),
            (
                "collections:deque([1]).get(0u);",
                "collections:Deque.get() expected an int as argument 1, got uint",
            ),
            (
                "collections:deque(1);",
                "collections:deque() expected a vec as argument 1, got int",
            ),
            (
                "collections:deque().push_back();",
                "collections:Deque.push_back() expected 1 argument, got 0",
            ),
            (
                "const push = collections:Deque.push_back; push(1, 2);",
                "collections:Deque.push_back() must be called on a collections:Deque",
            ),
            (
                "const d = collections:Deque:{}; d.push_back(1);",
                "collections:Deque.push_back() called on an object that its module did not make, or whose internal fields were changed",
            ),
        ],
    );
}

// ======================
// PriorityQueue
// ======================

#[test]
fn priority_queue_orders() {
    let out = ok(
        "queue-orders",
        r#"
        const pops = func(q) {
            const all = [];
            while !q.is_empty() { all.push([q.peek_priority(), q.peek(), q.pop()]); }
            return all;
        };

        const fill = func(q) {
            q.push("e", 5); q.push("a", 1); q.push("c", 3); q.push("a2", 1);
            q.push("d", 4); q.push("a3", 1); q.push("c2", 3);
            return q;
        };

        const q = collections:priority_queue();
        io:println(q.len(), q.is_empty(), q.pop(), q.peek(), q.peek_priority());
        fill(q);
        io:println(q, q.len());
        io:println(pops(q));
        io:println(pops(fill(collections:priority_queue({"order" = "min"}))) .len());
        io:println(pops(fill(collections:priority_queue({"order" = "max"}))));

        const texts = collections:priority_queue();
        texts.push(1, "b"); texts.push(2, "a"); texts.push(nil, "Z");
        io:println(pops(texts));

        const floats = collections:priority_queue();
        floats.push("x", 0.5); floats.push("y", -1.5);
        io:println(floats, floats.pop());
        floats.clear();
        io:println(floats.len(), floats.pop());
        "#,
    );

    assert_eq!(
        out,
        "0 true nil nil nil\n\
         collections:PriorityQueue (7 items) 7\n\
         [[1, \"a\", \"a\"], [1, \"a2\", \"a2\"], [1, \"a3\", \"a3\"], [3, \"c\", \"c\"], [3, \"c2\", \"c2\"], [4, \"d\", \"d\"], [5, \"e\", \"e\"]]\n\
         7\n\
         [[5, \"e\", \"e\"], [4, \"d\", \"d\"], [3, \"c\", \"c\"], [3, \"c2\", \"c2\"], [1, \"a\", \"a\"], [1, \"a2\", \"a2\"], [1, \"a3\", \"a3\"]]\n\
         [[\"Z\", nil, nil], [\"a\", 2, 2], [\"b\", 1, 1]]\n\
         collections:PriorityQueue (1 item) y\n\
         0 nil\n"
    );
}

/// Against a sort that is stable, with many ties and pops in the middle.
#[test]
fn priority_queue_is_a_stable_sort() {
    let out = ok(
        "queue-many",
        r#"
        const q = collections:priority_queue();
        const all = [];
        var x = 7;

        for (var i = 0; i < 500; i++) {
            x = (x * 31 + 11) % 101;
            q.push(i, x % 10);
            all.push([x % 10, i]);
        }

        all.sort_by(func(a, b) { return a[0] < b[0]; });

        for (var i = 0; i < 500; i++) {
            if q.pop() != all[i][1] { throw("order"); }
        }

        io:println("same");
        "#,
    );

    assert_eq!(out, "same\n");
}

#[test]
fn priority_queue_errors() {
    check_errors(
        "queue-errors",
        &[
            (
                "const q = collections:priority_queue(); q.push(1, 1); q.push(1, 2.0);",
                "collections:PriorityQueue.push() expected int, like the first priority, as argument 2, got f32",
            ),
            (
                "const q = collections:priority_queue(); q.push(1, 1); q.pop(); q.push(1, \"a\");",
                "collections:PriorityQueue.push() expected int, like the first priority, as argument 2, got string",
            ),
            (
                "const q = collections:priority_queue(); q.push(1, \"NaN\".parse_float());",
                "collections:PriorityQueue.push() the priority can't be NaN",
            ),
            (
                "const q = collections:priority_queue(); q.push(1, true);",
                "collections:PriorityQueue.push() expected a number or a string as argument 2, got bool",
            ),
            (
                "const q = collections:priority_queue(); q.push(1);",
                "collections:PriorityQueue.push() expected 2 arguments, got 1",
            ),
            (
                "collections:priority_queue({\"order\" = \"up\"});",
                "collections:priority_queue() got an unknown order \"up\": use \"min\" or \"max\"",
            ),
            (
                "collections:priority_queue({\"sort\" = \"min\"});",
                "collections:priority_queue() got an unknown option \"sort\" (valid options: \"order\")",
            ),
            (
                "collections:priority_queue(\"max\");",
                "collections:priority_queue() expected an options map as argument 1, got string",
            ),
        ],
    );
}

// ======================
// SortedMap
// ======================

#[test]
fn sorted_map_keeps_the_keys_in_order() {
    let out = ok(
        "sorted-basic",
        r#"
        const m = collections:sorted_map();
        io:println(m, m.is_empty(), m.first_key(), m.last_key(), m.keys(), m.values());

        m.set(30, "c"); m.set(10, "a"); m.set(40, "d"); m.set(20, "b"); m.set(10, "A");
        io:println(m, m.len(), m.is_empty());
        io:println(m.keys(), m.values(), m.first_key(), m.last_key());
        io:println(m.get(10), m.get(15), m.get(15, "none"), m.has(20), m.has(25));
        io:println(m.range(10, 30), m.range(11, 41), m.range(0, 10), m.range(30, 30), m.range(40, 10));
        io:println(m.remove(20), m.remove(20), m.keys(), m.values(), m.has(20));
        m.clear();
        io:println(m, m.first_key());

        const s = collections:sorted_map();
        s.set("b", 1); s.set("é", 2); s.set("Z", 3); s.set("a", nil); s.set("ab", 5);
        io:println(s);
        io:println(s.get("a", "default"), s.range("a", "b"));

        const u = collections:sorted_map();
        u.set(2u, [1]); u.set(1u, u);
        io:println(u);
        "#,
    );

    assert_eq!(
        out,
        "collections:SortedMap {} true nil nil [] []\n\
         collections:SortedMap {10 = \"A\", 20 = \"b\", 30 = \"c\", 40 = \"d\"} 4 false\n\
         [10, 20, 30, 40] [\"A\", \"b\", \"c\", \"d\"] 10 40\n\
         A nil none true false\n\
         [10, 20] [20, 30, 40] [] [] []\n\
         true false [10, 30, 40] [\"A\", \"c\", \"d\"] false\n\
         collections:SortedMap {} nil\n\
         collections:SortedMap {\"Z\" = 3, \"a\" = nil, \"ab\" = 5, \"b\" = 1, \"é\" = 2}\n\
         nil [\"a\", \"ab\"]\n\
         collections:SortedMap {1u = <cycle>, 2u = [1]}\n"
    );
}

#[test]
fn sorted_map_errors() {
    check_errors(
        "sorted-errors",
        &[
            (
                "const m = collections:sorted_map(); m.set(1, 1); m.set(\"a\", 1);",
                "collections:SortedMap.set() expected int, like the first key, as argument 1, got string",
            ),
            (
                "const m = collections:sorted_map(); m.set(1, 1); m.get(1u);",
                "collections:SortedMap.get() expected int, like the first key, as argument 1, got uint",
            ),
            (
                "const m = collections:sorted_map(); m.set(1, 1); m.range(0, 2b);",
                "collections:SortedMap.range() expected int, like the first key, as argument 2, got byte",
            ),
            (
                "collections:sorted_map().set(true, 1);",
                "collections:SortedMap.set() expected int, uint, byte or string as argument 1, got bool",
            ),
            (
                "collections:sorted_map().set(1.0, 1);",
                "collections:SortedMap.set() expected int, uint, byte or string as argument 1, got f32",
            ),
            (
                "type T { var x; } collections:sorted_map().has(T:{x = 1});",
                "collections:SortedMap.has() expected int, uint, byte or string as argument 1, got object: objects are compared by identity, use a key such as an id",
            ),
            (
                "collections:sorted_map().get();",
                "collections:SortedMap.get() expected 1 to 2 arguments, got 0",
            ),
            (
                "collections:sorted_map(1);",
                "collections:sorted_map() takes no arguments",
            ),
        ],
    );
}

// ======================
// What they have in common
// ======================

#[test]
fn frozen_collections_can_only_be_read() {
    let out = ok(
        "frozen-read",
        r#"
        const s = collections:set([1, 2]).freeze();
        io:println(s.has(1), s.len(), s.values(), s.union(s), s.is_subset(s), s.is_frozen());
        const c = s.copy();
        c.add(3);
        io:println(c);

        const inside = [1];
        const d = collections:deque([inside, 2]).freeze();
        io:println(d.front(), d.back(), d.get(1), d.len(), d.values(), d, inside.is_frozen());

        const q = collections:priority_queue();
        q.push("a", 1);
        q.freeze();
        io:println(q.peek(), q.peek_priority(), q.len(), q);

        const m = collections:sorted_map();
        m.set(1, "a");
        m.freeze();
        io:println(m.get(1), m.has(1), m.keys(), m.values(), m.first_key(), m.range(0, 9), m);
        "#,
    );

    assert_eq!(
        out,
        "true 2 [1, 2] collections:Set [1, 2] true true\n\
         collections:Set [1, 2, 3]\n\
         [1] 2 2 2 [[1], 2] collections:Deque [[1], 2] true\n\
         a 1 1 collections:PriorityQueue (1 item)\n\
         a true [1] [\"a\"] 1 [1] collections:SortedMap {1 = \"a\"}\n"
    );

    for (create, what, kind, calls) in [
        ("set()", "set", "Set", "add(1) remove(1) clear()"),
        (
            "deque()",
            "deque",
            "Deque",
            "push_back(1) push_front(1) pop_back() pop_front() clear()",
        ),
        (
            "priority_queue()",
            "priority queue",
            "PriorityQueue",
            "push(1,1) pop() clear()",
        ),
        (
            "sorted_map()",
            "sorted map",
            "SortedMap",
            "set(1,1) remove(1) clear()",
        ),
    ] {
        for call in calls.split(' ') {
            let method = call.split('(').next().unwrap();

            check_errors(
                "frozen-change",
                &[(
                    &format!("collections:{create}.freeze().{call};"),
                    &format!("collections:{kind}.{method}() called on a frozen {what}"),
                )],
            );
        }
    }
}

#[test]
fn they_have_types_and_print() {
    let source = r#"
import("io") as io;
import("strings") as strings;
import("collections") as collections;

type Point { var x; func __string(self) { return "P" .. strings:from(self.x); } }

func main() {
    const all = [collections:set(), collections:deque(), collections:priority_queue(), collections:sorted_map()];

    for (var i = 0; i < 4; i++) {
        const c = all[i];
        io:println(c is collections:Set, c is collections:Deque, c is collections:PriorityQueue, c is collections:SortedMap);
    }

    io:println(all);
    io:println({"s" = collections:set([1, "a", 2u, 3b, false])});

    const d = collections:deque([Point:{x = 1}, "a\"b", 1.5, nil]);
    d.push_back(d);
    io:println(d);
    io:println(strings:from(d) == d.__string(), d.__string().len());

    var deep = collections:deque();
    for (var i = 0; i < 150; i++) { deep = collections:deque([deep]); }
    io:println(strings:from(deep).contains("..."));
}
"#;

    assert_eq!(
        run_ok("collections-print", source),
        "true false false false\n\
         false true false false\n\
         false false true false\n\
         false false false true\n\
         [collections:Set [], collections:Deque [], collections:PriorityQueue (0 items), collections:SortedMap {}]\n\
         {\"s\" = collections:Set [1, \"a\", 2, 3, false]}\n\
         collections:Deque [P1, \"a\\\"b\", 1.5, nil, <cycle>]\n\
         true 49\n\
         true\n"
    );
}

/// The field `len` of a collection wins over the method that every object has.
#[test]
fn their_methods_win_over_the_ones_of_objects() {
    let out = ok(
        "collections-methods",
        r#"
        const m = collections:sorted_map();
        m.set("only", 1);
        io:println(m.len(), m.keys(), collections:deque([1, 2, 3]).len());
        "#,
    );

    assert_eq!(out, "1 [\"only\"] 3\n");
}

// ======================
// Garbage collector
// ======================

/// Nothing but the collections and the channel holds the objects, and the
/// collector runs all the time.
#[test]
fn what_they_hold_survives_the_garbage_collector() {
    let dir = temp_dir("collections-gc");
    let file = write_file(
        &dir,
        "gc.fire",
        r#"
import("strings") as strings;
import("collections") as collections;
import("channels") as channels;

type Item { var id; var name; }

func item(i) { return Item:{id = i, name = "item " .. strings:from(i)}; }

func check(found, i) {
    if found.id != i || found.name != "item " .. strings:from(i) { throw("lost " .. strings:from(i)); }
}

func main() {
    const n = 30;
    const set = collections:set();
    const deque = collections:deque();
    const queue = collections:priority_queue();
    const sorted = collections:sorted_map();
    const channel = channels:new();

    for (var i = 0; i < n; i++) {
        set.add("item " .. strings:from(i));
        deque.push_back(item(i));
        deque.push_front(item(0 - i));
        queue.push(item(i), "p" .. strings:from(100 + i));
        sorted.set("k" .. strings:from(100 + n - i), item(n - i));
        channel.send(item(i));
    }

    for (var i = 0; i < n; i++) {
        if set.values()[i] != "item " .. strings:from(i) { throw("lost a key"); }
        check(deque.get(n - 1 - i), 0 - i);
        check(deque.get(n + i), i);
        check(queue.pop(), i);
        check(sorted.get("k" .. strings:from(101 + i)), i + 1);
        check(channel.receive(), i);
    }
}
"#,
    );

    let mut fire = FireEnv::new();
    fire.set_garbage_collector_interval(Duration::ZERO);

    let result = execute_with_env(fire, &AxolTarget::File(file), &AxolRunOptions::default());

    assert!(result.is_ok(), "{}", result.unwrap_err());
}

/// Neither the module nor the types keep a collection that nobody uses.
#[test]
fn collections_that_are_dropped_are_collected() {
    const SOURCE: &str = r#"
import("collections") as collections;
import("channels") as channels;

func main() {
    for (var i = 0; i < 3000; i++) {
        collections:set([i]);
        collections:deque([[i]]).push_front([i]);
        collections:priority_queue().push([i], i);
        collections:sorted_map().set(i, [i]);
        channels:new().send([i]);
    }
}
"#;

    let dir = temp_dir("collections-dropped");
    let file = write_file(&dir, "dropped.fire", SOURCE);

    let mut fire = FireEnv::new();
    fire.set_garbage_collector_min_values(1000);

    let AxolEnvironment {
        mut fire,
        imports,
        package,
    } = prepare(fire, None, &AxolRunOptions::default()).unwrap();

    let importer = AxolImporter { file, package };
    let unit = load_and_init(&mut fire, &imports, importer, SOURCE).unwrap();
    let before = fire.heap().len();

    fire.run_global_function("main", &unit, Vec::new()).unwrap();

    let after = fire.heap().len();

    // The loop creates tens of thousands of values.
    assert!(after < 2 * before + 3000, "{before} -> {after}");
}
