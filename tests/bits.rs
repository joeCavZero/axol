//! `bits`: operations on the bits of `int`, `uint` and `byte`.

mod common;

use common::*;

const MODULES: [&str; 2] = ["io", "bits"];

/// Runs each `(expression, expected)` in one program, printing one a line.
fn check(name: &str, cases: &[(&str, &str)]) {
    let body: String = cases
        .iter()
        .map(|(expression, _)| format!("io:println({expression});\n"))
        .collect();

    let out = run_ok(name, &program(&MODULES, &body));
    let lines: Vec<&str> = out.lines().collect();

    assert_eq!(lines.len(), cases.len(), "{out}");

    for (line, (expression, expected)) in lines.iter().zip(cases) {
        assert_eq!(line, expected, "{expression}");
    }
}

#[test]
fn combining() {
    check(
        "bits-combine",
        &[
            (
                "bits:and(12, 10), bits:or(12, 10), bits:xor(12, 10)",
                "8 14 6",
            ),
            (
                "bits:and(12u, 10u), bits:or(12u, 10u), bits:xor(12u, 10u)",
                "8 14 6",
            ),
            (
                "bits:and(12b, 10b), bits:or(12b, 10b), bits:xor(12b, 10b)",
                "8 14 6",
            ),
            (
                "bits:and(-1, 255), bits:or(-8, 1), bits:xor(-1, -1)",
                "255 -7 0",
            ),
            ("bits:not(0), bits:not(-1), bits:not(5)", "-1 0 -6"),
            (
                "bits:not(0u), bits:not(0b), bits:not(240b)",
                "18446744073709551615 255 15",
            ),
            (
                "bits:and(1, 1) is int, bits:or(1u, 1u) is uint, bits:not(1b) is byte",
                "true true true",
            ),
        ],
    );
}

#[test]
fn moving() {
    check(
        "bits-move",
        &[
            (
                "bits:shl(1, 4), bits:shl(1u, 63), bits:shl(1b, 7)",
                "16 9223372036854775808 128",
            ),
            (
                "bits:shl(1, 63), bits:shl(255b, 4), bits:shl(3, 0)",
                "-9223372036854775808 240 3",
            ),
            // The sign stays in an int, and zeros come in otherwise.
            (
                "bits:shr(-8, 1), bits:shr(-1, 63), bits:shr(8, 3)",
                "-4 -1 1",
            ),
            ("bits:shr(bits:not(0u), 63), bits:shr(128b, 7)", "1 1"),
            (
                "bits:rotl(129b, 1), bits:rotr(129b, 1), bits:rotl(129b, 0)",
                "3 192 129",
            ),
            (
                "bits:rotl(-9223372036854775807, 1), bits:rotr(1u, 1)",
                "3 9223372036854775808",
            ),
            ("bits:rotr(1, 1)", "-9223372036854775808"),
            (
                "bits:shl(1b, 1) is byte, bits:shr(1u, 1) is uint, bits:rotl(1, 1) is int",
                "true true true",
            ),
        ],
    );
}

#[test]
fn counting() {
    check(
        "bits-count",
        &[
            (
                "bits:count_ones(255), bits:count_ones(-1), bits:count_ones(7u), bits:count_ones(5b)",
                "8 64 3 2",
            ),
            (
                "bits:count_zeros(0), bits:count_zeros(1u), bits:count_zeros(5b)",
                "64 63 6",
            ),
            (
                "bits:leading_zeros(1), bits:leading_zeros(-1), bits:leading_zeros(0u), bits:leading_zeros(1b)",
                "63 0 64 7",
            ),
            (
                "bits:trailing_zeros(8), bits:trailing_zeros(0), bits:trailing_zeros(2u), bits:trailing_zeros(0b)",
                "3 64 1 8",
            ),
            ("bits:width(1), bits:width(1u), bits:width(1b)", "64 64 8"),
            (
                "bits:count_ones(1b) is int, bits:width(1u) is int",
                "true true",
            ),
        ],
    );
}

#[test]
fn one_bit() {
    check(
        "bits-one",
        &[
            (
                "bits:get(5, 0), bits:get(5, 1), bits:get(5, 2)",
                "true false true",
            ),
            (
                "bits:get(-1, 63), bits:get(1u, 63), bits:get(128b, 7)",
                "true false true",
            ),
            (
                "bits:set(0, 3, true), bits:set(15, 0, false), bits:set(8, 3, true)",
                "8 14 8",
            ),
            (
                "bits:set(0, 63, true), bits:set(0u, 63, true)",
                "-9223372036854775808 9223372036854775808",
            ),
            ("bits:set(255b, 7, false), bits:set(0b, 7, true)", "127 128"),
            (
                "bits:set(1b, 1, true) is byte, bits:set(1u, 1, true) is uint",
                "true true",
            ),
        ],
    );
}

#[test]
fn errors() {
    let mut cases: Vec<(String, String)> = Vec::new();

    for name in ["shl", "shr", "rotl", "rotr", "get"] {
        for (value, position, last) in [
            ("1", "-1", 63),
            ("1", "64", 63),
            ("1u", "64", 63),
            ("1b", "8", 7),
        ] {
            cases.push((
                format!("bits:{name}({value}, {position});"),
                format!(
                    "bits:{name}() expected an int from 0 to {last} as argument 2, got {position}"
                ),
            ));
        }
    }

    for (body, expected) in [
        (
            "bits:set(1b, 8, true);",
            "bits:set() expected an int from 0 to 7 as argument 2, got 8",
        ),
        (
            "bits:set(1, 1, 1);",
            "bits:set() expected a bool as argument 3, got int",
        ),
        (
            "bits:shl(1, 1u);",
            "bits:shl() expected an int as argument 2, got uint",
        ),
        (
            "bits:and(1, 1u);",
            "bits:and() expected two values of the same type, got int and uint",
        ),
        (
            "bits:or(1b, 1);",
            "bits:or() expected two values of the same type, got byte and int",
        ),
        (
            "bits:xor(1u, 1b);",
            "bits:xor() expected two values of the same type, got uint and byte",
        ),
        (
            "bits:and(1, true);",
            "bits:and() expected int, uint or byte as argument 2, got bool",
        ),
        (
            "bits:not(1.5);",
            "bits:not() expected int, uint or byte as argument 1, got f32",
        ),
        (
            "bits:count_ones();",
            "bits:count_ones() expected 1 argument, got 0",
        ),
        ("bits:and(1);", "bits:and() expected 2 arguments, got 1"),
    ] {
        cases.push((body.to_string(), expected.to_string()));
    }

    for (body, expected) in cases {
        let error = run_err("bits-errors", &program(&MODULES, &body));

        assert!(
            error.starts_with(&format!("error: {expected}\n")),
            "{body}\n{error}"
        );
    }
}
