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
