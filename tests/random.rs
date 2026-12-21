mod common;

use common::*;

fn random_ok(name: &str, body: &str) -> String {
    run_ok(name, &program(&["io", "random"], body))
}

fn random_err(name: &str, body: &str) -> String {
    run_err(name, &program(&["io", "random"], body))
}

#[test]
fn same_seed_same_sequence() {
    let body = r#"
        random:seed(42);
        io:println(random:integer(0, 1000000), random:unsigned(0u, 1000u), random:float(), random:boolean(), random:bytes(4));
        io:println(random:shuffle([1, 2, 3, 4, 5]), random:choice(["a", "b", "c"]));
        random:seed(42u);
        io:println(random:integer(0, 1000000));
    "#;

    let first = random_ok("random_seed_a", body);
    let second = random_ok("random_seed_b", body);

    assert_eq!(first, second);

    // Seeding again restarts the sequence (int and uint seeds of the same
    // value are the same seed).
    let lines: Vec<&str> = first.lines().collect();
    let first_value = lines[0].split(' ').next().unwrap();
    assert_eq!(lines[2], first_value);
}

#[test]
fn unseeded_runs_differ() {
    let body = "io:println(random:integer(0, 9223372036854775807));";

    let first = random_ok("random_unseeded_a", body);
    let second = random_ok("random_unseeded_b", body);

    assert_ne!(first, second);
}

#[test]
fn integer_stays_in_range_and_covers_it() {
    let out = random_ok(
        "random_dice",
        r#"
        var counts = {1 = 0, 2 = 0, 3 = 0, 4 = 0, 5 = 0, 6 = 0};
        var i = 0;
        var outside = 0;

        while i < 10000 {
            const roll = random:integer(1, 6);

            if roll < 1 || roll > 6 {
                outside += 1;
            } else {
                counts[roll] = counts[roll] + 1;
            }

            i += 1;
        }

        var all_seen = true;

        for each _, count in counts {
            if count == 0 {
                all_seen = false;
            }
        }

        io:println(outside, all_seen, counts.len());
        "#,
    );

    assert_eq!(out, "0 true 6\n");
}

#[test]
fn float_in_unit_interval() {
    let out = random_ok(
        "random_float",
        r#"
        var i = 0;
        var bad = 0;

        while i < 10000 {
            const x = random:float();

            if x < 0.0f64 || x >= 1.0f64 {
                bad += 1;
            }

            i += 1;
        }

        io:println(bad, random:float() is f64);
        "#,
    );

    assert_eq!(out, "0 true\n");
}

#[test]
fn shuffle_keeps_items_and_original() {
    let source = r#"
import("io") as io;
import("random") as random;

func differ(a, b) {
    var i = 0;

    for each x in a {
        if x != b[i] {
            return true;
        }

        i += 1;
    }

    return false;
}

func main() {
    random:seed(7);
    const original = [1, 2, 3, 4, 5, 6, 7, 8];
    const shuffled = random:shuffle(original);

    var sum = 0;
    var seen = {};

    for each x in shuffled {
        sum += x;
        seen[x] = true;
    }

    io:println(original);
    io:println(sum, seen.len());

    // Over many shuffles, some order must differ from the original.
    var changed = false;
    var i = 0;

    while i < 20 {
        if differ(random:shuffle(original), original) {
            changed = true;
        }

        i += 1;
    }

    io:println(changed);
}
"#;

    let out = run_ok("random_shuffle", source);

    assert_eq!(out, "[1, 2, 3, 4, 5, 6, 7, 8]\n36 8\ntrue\n");
}

#[test]
fn choice_of_empty_vec_is_an_error() {
    let err = random_err("random_choice_empty", "random:choice([]);");

    assert!(
        err.contains("random:choice() cannot choose from an empty vec"),
        "{err}"
    );
}

#[test]
fn min_above_max_is_an_error() {
    let err = random_err("random_int_bounds", "random:integer(5, 1);");

    assert!(
        err.contains("random:integer() expected min <= max, got 5 and 1"),
        "{err}"
    );
}

#[test]
fn bytes_and_boolean() {
    let out = random_ok(
        "random_bytes",
        r#"
        const b = random:bytes(5);
        var count = 0;
        var all_bytes = true;

        for each x in b {
            count += 1;

            if !(x is byte) {
                all_bytes = false;
            }
        }

        io:println(count, all_bytes, random:bytes(0), random:boolean() is bool);
        "#,
    );

    assert_eq!(out, "5 true [] true\n");
}
