mod common;

use common::*;

fn strings_ok(name: &str, body: &str) -> String {
    run_ok(name, &program(&["io", "strings"], body))
}

fn strings_err(name: &str, body: &str) -> String {
    run_err(name, &program(&["io", "strings"], body))
}

#[test]
fn counts_characters_not_bytes() {
    let out = strings_ok(
        "strings_unicode",
        r#"
        io:println("ação".len(), "ação".byte_len());
        io:println("a😀b".len(), "a😀b".byte_len());
        io:println("ação".slice(1, 3), "a😀b".slice(1, 2));
        io:println("ação😀x".find("x"), "ãaã".rfind("ã"), "abc".find("z"));
        io:println("ação😀".reverse());
        io:println("aç😀".chars());
        io:println("".is_empty(), "a".is_empty());
        "#,
    );

    assert_eq!(
        out,
        "4 6\n\
         3 6\n\
         çã 😀\n\
         5 2 nil\n\
         😀oãça\n\
         [\"a\", \"ç\", \"😀\"]\n\
         true false\n"
    );
}

#[test]
fn split_join_lines_words() {
    let out = strings_ok(
        "strings_split",
        r#"
        io:println("a,,b".split(","), "abc".split(","), "a--b".split("--"));
        io:println(["a", "b", "c"].join(", "), [].join("-"));
        io:println("a\r\nb\nc\n".lines(), "".lines(), "a\n\nb".lines());
        io:println("  one\ttwo \n three  ".words(), "   ".words());
        "#,
    );

    assert_eq!(
        out,
        "[\"a\", \"\", \"b\"] [\"abc\"] [\"a\", \"b\"]\n\
         a, b, c \n\
         [\"a\", \"b\", \"c\"] [] [\"a\", \"\", \"b\"]\n\
         [\"one\", \"two\", \"three\"] []\n"
    );
}

#[test]
fn join_rejects_non_strings() {
    let err = strings_err("strings_join_int", r#"["a", 1].join(",");"#);

    assert!(
        err.contains(
            "join() expected only strings, but item 1 is int: convert it with strings:from(x)"
        ),
        "{err}"
    );
}

#[test]
fn transformations() {
    let out = strings_ok(
        "strings_transform",
        r#"
        io:println("ação".upper(), "AÇÃO".lower());
        io:println("[" .. "  a b  ".trim() .. "]", "[" .. "  a ".trim_start() .. "]", "[" .. " a  ".trim_end() .. "]");
        io:println("a-b-c".replace("-", "+"), "aaa".replace("a", "bb"), "abc".replace("x", "y"));
        io:println("ab".repeat(3), "[" .. "x".repeat(0) .. "]");
        io:println("fire".starts_with("fi"), "fire".ends_with("re"), "fire".contains("ir"), "fire".contains("x"));
        "#,
    );

    assert_eq!(
        out,
        "AÇÃO ação\n\
         [a b] [a ] [ a]\n\
         a+b+c bbbbbb abc\n\
         ababab []\n\
         true true true false\n"
    );
}

#[test]
fn padding() {
    let out = strings_ok(
        "strings_pad",
        r#"
        io:println("7".pad_start(3, "0"), "ab".pad_end(4, "."), "ação".pad_start(6, "ç"));
        io:println("long".pad_start(2, " "), "long".pad_end(4, " "));
        "#,
    );

    assert_eq!(out, "007 ab.. ççação\nlong long\n");

    let err = strings_err("strings_pad_fill", r#""a".pad_start(3, "ab");"#);
    assert!(
        err.contains("pad_start() expected a fill of exactly 1 character, got \"ab\""),
        "{err}"
    );
}

#[test]
fn parsing() {
    let out = strings_ok(
        "strings_parse",
        r#"
        io:println("42".parse_int(), "-7".parse_int(), " 1".parse_int(), "1.5".parse_int(), "".parse_int());
        io:println("7".parse_uint(), "-7".parse_uint(), "7".parse_uint() is uint);
        io:println("2.5".parse_float(), "-1e3".parse_float(), "x".parse_float(), "2.5".parse_float() is f64);
        "#,
    );

    assert_eq!(
        out,
        "42 -7 nil nil nil\n\
         7 nil true\n\
         2.5 -1000 nil true\n"
    );
}

#[test]
fn bytes_round_trip() {
    let out = strings_ok(
        "strings_bytes",
        r#"
        io:println("aç".bytes());
        io:println(strings:from_bytes("ação".bytes()));
        io:println(strings:from_bytes([255b, 0b]));
        "#,
    );

    assert_eq!(out, "[97, 195, 167]\nação\nnil\n");
}

#[test]
fn from_matches_print() {
    let out = strings_ok(
        "strings_from",
        r#"
        io:println(strings:from([1, "a", nil]));
        io:println(strings:from({"k" = [true]}));
        io:println(strings:from("plain"), strings:from(1.5), strings:from(3u));
        "#,
    );

    assert_eq!(
        out,
        "[1, \"a\", nil]\n\
         {\"k\" = [true]}\n\
         plain 1.5 3\n"
    );
}

#[test]
fn from_uses_string_method() {
    let source = r#"
import("io") as io;
import("strings") as strings;

type Vec2 {
    var x: int;
    var y: int;

    func __string(self) {
        return "<" .. strings:from(self.x) .. ", " .. strings:from(self.y) .. ">";
    }
}

type Plain {
    var a: int;
}

func main() {
    io:println(strings:from(Vec2:{x = 1, y = 2}));
    io:println(strings:from([Vec2:{x = 3, y = 4}]));
    io:println(strings:from(Plain:{a = 1}));
}
"#;

    let out = run_ok("strings_from_object", source);

    assert_eq!(out, "<1, 2>\n[<3, 4>]\nobject {a = 1}\n");
}

#[test]
fn index_errors() {
    let err = strings_err("strings_slice_range", r#""ação".slice(0, 5);"#);
    assert!(
        err.contains("slice() index 5 is out of range for a string of 4 characters"),
        "{err}"
    );

    let err = strings_err("strings_slice_order", r#""abc".slice(2, 1);"#);
    assert!(err.contains("slice() start 2 is after end 1"), "{err}");

    let err = strings_err("strings_slice_negative", r#""abc".slice(-1, 1);"#);
    assert!(
        err.contains("slice() expected a non-negative int as argument 1, got -1"),
        "{err}"
    );
}

#[test]
fn empty_separator_errors() {
    let err = strings_err("strings_split_empty", r#""abc".split("");"#);
    assert!(
        err.contains("split() cannot split on an empty separator: use chars()"),
        "{err}"
    );

    let err = strings_err("strings_replace_empty", r#""abc".replace("", "x");"#);
    assert!(
        err.contains("replace() cannot replace an empty string"),
        "{err}"
    );
}

#[test]
fn wrong_argument_type() {
    let err = strings_err("strings_len_int", r#""a".contains(5);"#);

    assert!(
        err.contains("contains() expected a string as argument 1, got int"),
        "{err}"
    );
}

#[test]
fn the_module_only_builds_strings() {
    for name in ["len", "split", "join", "upper", "parse_int"] {
        let err = strings_err("strings_moved", &format!("strings:{name};"));
        assert!(
            err.contains(&format!("attribute not found: '{name}'")),
            "{err}"
        );
    }
}

#[test]
fn kinds_of_characters() {
    let methods = [
        "is_alphabetic",
        "is_numeric",
        "is_alphanumeric",
        "is_whitespace",
        "is_upper",
        "is_lower",
        "is_digit",
    ];

    // The string, and the methods that are true for it.
    let cases: [(&str, &[&str]); 16] = [
        ("", &[]),
        ("abc", &["is_alphabetic", "is_alphanumeric", "is_lower"]),
        ("ABC", &["is_alphabetic", "is_alphanumeric", "is_upper"]),
        ("aB", &["is_alphabetic", "is_alphanumeric"]),
        ("ação", &["is_alphabetic", "is_alphanumeric", "is_lower"]),
        ("ÉÃ", &["is_alphabetic", "is_alphanumeric", "is_upper"]),
        ("日本", &["is_alphabetic", "is_alphanumeric"]),
        ("a1", &["is_alphanumeric"]),
        ("a b", &[]),
        ("a_b", &[]),
        ("0123456789", &["is_numeric", "is_alphanumeric", "is_digit"]),
        ("½", &["is_numeric", "is_alphanumeric"]),
        ("٣", &["is_numeric", "is_alphanumeric"]),
        ("-1", &[]),
        (" \\t\\n\u{a0}", &["is_whitespace"]),
        ("😀", &[]),
    ];

    let mut body = String::new();
    let mut expected = String::new();

    for (text, yes) in cases {
        for method in methods {
            body.push_str(&format!("io:println(\"{text}\".{method}());\n"));
            expected.push_str(&format!("{}\n", yes.contains(&method)));
        }
    }

    let out = strings_ok("strings_kinds", &body);

    for (at, (got, want)) in out.lines().zip(expected.lines()).enumerate() {
        let (text, _) = cases[at / methods.len()];
        let method = methods[at % methods.len()];

        assert_eq!(got, want, "{text:?}.{method}()");
    }

    assert_eq!(out, expected);

    let err = strings_err("strings_kinds_arity", "\"a\".is_digit(1);");
    assert!(
        err.starts_with("error: is_digit() takes no arguments\n"),
        "{err}"
    );
}

#[test]
fn code_points() {
    let out = strings_ok(
        "strings_codes",
        r#"
        io:println("a".code(0), "aç😀".code(1), "aç😀".code(2));
        io:println(strings:from_code(97), strings:from_code(231), strings:from_code(128512));
        io:println(strings:from_code("é".code(0)) == "é", strings:from_code(1114111).code(0));
        io:println(strings:from_code(55296), strings:from_code(57343), strings:from_code(1114112), strings:from_code(-1));
        io:println(strings:from_code(0).len(), strings:from_code(4294967393));
        "#,
    );

    assert_eq!(
        out,
        "97 231 128512\na ç 😀\ntrue 1114111\nnil nil nil nil\n1 nil\n"
    );

    for (body, expected) in [
        (
            "\"ação\".code(4);",
            "code() index 4 is out of range for a string of 4 characters",
        ),
        (
            "\"a\".code(-1);",
            "code() expected a non-negative int as argument 1, got -1",
        ),
        (
            "\"a\".code(\"b\");",
            "code() expected an int as argument 1, got string",
        ),
        ("\"a\".code();", "code() expected 1 argument, got 0"),
        (
            "strings:from_code(97u);",
            "strings:from_code() expected an int as argument 1, got uint",
        ),
    ] {
        let err = strings_err("strings_code_errors", body);

        assert!(err.starts_with(&format!("error: {expected}\n")), "{err}");
    }
}

/// The output of a test is not a terminal.
#[test]
fn io_is_terminal() {
    let out = strings_ok(
        "io_is_terminal",
        "io:println(io:is_terminal(\"stdin\"), io:is_terminal(\"stdout\"), io:is_terminal(\"stderr\"));",
    );

    assert_eq!(out, "false false false\n");

    for (body, expected) in [
        (
            "io:is_terminal(\"screen\");",
            "io:is_terminal() got an unknown stream \"screen\": use \"stdin\", \"stdout\" or \"stderr\"",
        ),
        (
            "io:is_terminal(1);",
            "io:is_terminal() expected a string as argument 1, got int",
        ),
        (
            "io:is_terminal();",
            "io:is_terminal() expected 1 argument, got 0",
        ),
    ] {
        let err = strings_err("io_is_terminal_errors", body);

        assert!(err.starts_with(&format!("error: {expected}\n")), "{err}");
    }
}
