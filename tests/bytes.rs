//! `bytes`: numbers to bytes and back, and hexadecimal.

mod common;

use common::*;

const MODULES: [&str; 2] = ["io", "bytes"];

fn ok(name: &str, body: &str) -> String {
    run_ok(name, &program(&MODULES, body))
}

/// Runs each `(body, expected error)` in a program of its own.
fn check_errors(name: &str, cases: &[(&str, &str)]) {
    for (body, expected) in cases {
        let error = run_err(name, &program(&MODULES, body));

        assert!(
            error.starts_with(&format!("error: {expected}\n")),
            "{body}\n{error}"
        );
    }
}

#[test]
fn every_type_goes_there_and_back_in_both_orders() {
    // The type, a value in Fire, its bytes from the lowest, and how it prints.
    let cases = [
        ("i8", "-128", "80", "-128"),
        ("i8", "127", "7f", "127"),
        ("i16", "-2", "feff", "-2"),
        ("i16", "-32768", "0080", "-32768"),
        ("i32", "2147483647", "ffffff7f", "2147483647"),
        ("i32", "-2147483648", "00000080", "-2147483648"),
        ("i64", "1", "0100000000000000", "1"),
        (
            "i64",
            "9223372036854775807",
            "ffffffffffffff7f",
            "9223372036854775807",
        ),
        (
            "i64",
            "-9223372036854775807 - 1",
            "0000000000000080",
            "-9223372036854775808",
        ),
        ("u8", "255b", "ff", "255"),
        ("u16", "65535u", "ffff", "65535"),
        ("u16", "258u", "0201", "258"),
        ("u32", "4294967295u", "ffffffff", "4294967295"),
        (
            "u64",
            "18446744073709551615u",
            "ffffffffffffffff",
            "18446744073709551615",
        ),
        ("f32", "1.5f32", "0000c03f", "1.5"),
        ("f32", "(0.0 - 1.0) * 0.0", "00000080", "-0"),
        ("f64", "1.5 as f64", "000000000000f83f", "1.5"),
        ("f64", "\"-0\".parse_float()", "0000000000000080", "-0"),
        ("f64", "\"inf\".parse_float()", "000000000000f07f", "inf"),
        ("f64", "\"NaN\".parse_float()", "000000000000f87f", "NaN"),
    ];

    let mut body = String::new();
    let mut expected = String::new();

    for (kind, value, le, printed) in cases {
        body.push_str(&format!(
            "{{ const value = {value};
               const le = bytes:encode(value, {kind:?}, \"le\");
               const be = bytes:encode(value, {kind:?}, \"be\");
               io:println({kind:?}, bytes:to_hex(le), bytes:to_hex(be),
                   bytes:decode(le, {kind:?}, \"le\"), bytes:decode(be, {kind:?}, \"be\"),
                   le.len() == bytes:size({kind:?})); }}\n"
        ));

        let be: String = (0..le.len() / 2)
            .rev()
            .map(|at| &le[2 * at..2 * at + 2])
            .collect();

        expected.push_str(&format!("{kind} {le} {be} {printed} {printed} true\n"));
    }

    assert_eq!(ok("bytes-round-trip", &body), expected);
}

#[test]
fn decode_gives_the_type_of_fire() {
    let out = ok(
        "bytes-types",
        r#"
        const v = [1b, 2b, 3b, 4b, 5b, 6b, 7b, 8b];
        io:println(bytes:decode(v, "i16", "le") is int, bytes:decode(v, "u8", "le") is byte);
        io:println(bytes:decode(v, "u16", "le") is uint, bytes:decode(v, "f32", "le") is f32);
        io:println(bytes:decode(v, "f64", "le") is f64, bytes:encode(1, "i8", "be")[0] is byte);
        io:println(["i8", "u8", "i16", "u16", "i32", "u32", "f32", "i64", "u64", "f64"].transform(bytes:size));
        "#,
    );

    assert_eq!(
        out,
        "true true\ntrue true\ntrue true\n[1, 1, 2, 2, 4, 4, 4, 8, 8, 8]\n"
    );
}

#[test]
fn decode_starts_at_the_offset() {
    let out = ok(
        "bytes-offset",
        r#"
        const v = [9b, 0b, 1b, 2b, 9b];
        io:println(bytes:decode(v, "u16", "be", 1), bytes:decode(v, "u16", "le", 1));
        io:println(bytes:decode(v, "u8", "le", 4), bytes:decode(v, "i32", "be", 1), bytes:decode(v, "u8", "be", 0));
        "#,
    );

    assert_eq!(out, "1 256\n9 66057 9\n");
}

#[test]
fn hexadecimal() {
    let out = ok(
        "bytes-hex",
        r#"
        io:println(bytes:to_hex([0b, 15b, 171b, 255b]), bytes:to_hex([]) == "");
        io:println(bytes:from_hex("000fabFF"), bytes:from_hex(""));
        io:println(bytes:from_hex("abc"), bytes:from_hex("0g"), bytes:from_hex("0x10"), bytes:from_hex("a b "), bytes:from_hex("éé"));
        "#,
    );

    assert_eq!(
        out,
        "000fabff true\n[0, 15, 171, 255] []\nnil nil nil nil nil\n"
    );
}

#[test]
fn errors() {
    check_errors(
        "bytes-errors",
        &[
            (
                "bytes:encode(128, \"i8\", \"le\");",
                "bytes:encode() 128 is out of range for \"i8\" (-128 to 127)",
            ),
            (
                "bytes:encode(-32769, \"i16\", \"le\");",
                "bytes:encode() -32769 is out of range for \"i16\" (-32768 to 32767)",
            ),
            (
                "bytes:encode(2147483648, \"i32\", \"le\");",
                "bytes:encode() 2147483648 is out of range for \"i32\" (-2147483648 to 2147483647)",
            ),
            (
                "bytes:encode(65536u, \"u16\", \"le\");",
                "bytes:encode() 65536 is out of range for \"u16\" (0 to 65535)",
            ),
            (
                "bytes:encode(4294967296u, \"u32\", \"be\");",
                "bytes:encode() 4294967296 is out of range for \"u32\" (0 to 4294967295)",
            ),
            (
                "bytes:encode(1, \"u16\", \"le\");",
                "bytes:encode() expected uint for \"u16\", got int",
            ),
            (
                "bytes:encode(1, \"u8\", \"le\");",
                "bytes:encode() expected byte for \"u8\", got int",
            ),
            (
                "bytes:encode([1], \"i8\", \"le\");",
                "bytes:encode() expected a number as argument 1, got vec",
            ),
            (
                "bytes:encode(1, \"int\", \"le\");",
                "bytes:encode() unknown type \"int\" (valid: i8, i16, i32, i64, u8, u16, u32, u64, f32, f64)",
            ),
            (
                "bytes:size(\"usize\");",
                "bytes:size() unknown type \"usize\" (valid: i8, i16, i32, i64, u8, u16, u32, u64, f32, f64)",
            ),
            (
                "bytes:encode(1, \"i8\", \"little\");",
                "bytes:encode() got an unknown byte order \"little\": use \"le\" or \"be\"",
            ),
            (
                "bytes:encode(1, \"i8\");",
                "bytes:encode() expected 3 arguments, got 2",
            ),
            (
                "bytes:decode([1b, 2b, 3b, 4b], \"i32\", \"le\", 1);",
                "bytes:decode() \"i32\" takes 4 bytes, but there are only 3 from offset 1: 1 missing",
            ),
            (
                "bytes:decode([], \"u8\", \"le\");",
                "bytes:decode() \"u8\" takes 1 byte, but there are only 0 from offset 0: 1 missing",
            ),
            (
                "bytes:decode([1b], \"u16\", \"le\", 9);",
                "bytes:decode() \"u16\" takes 2 bytes, but there are only 0 from offset 9: 2 missing",
            ),
            (
                "bytes:decode([1b], \"u8\", \"le\", -1);",
                "bytes:decode() expected a non-negative int as argument 4, got -1",
            ),
            (
                "bytes:decode([1], \"u8\", \"le\");",
                "bytes:decode() expected a vec of byte as argument 1, but item 0 is int",
            ),
            (
                "bytes:to_hex(\"abc\");",
                "bytes:to_hex() expected a vec of byte as argument 1, got string",
            ),
            (
                "bytes:from_hex(12);",
                "bytes:from_hex() expected a string as argument 1, got int",
            ),
        ],
    );
}
