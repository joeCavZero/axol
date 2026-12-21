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
        io:println(strings:len("ação"), strings:byte_len("ação"));
        io:println(strings:len("a😀b"), strings:byte_len("a😀b"));
        io:println(strings:slice("ação", 1, 3), strings:slice("a😀b", 1, 2));
        io:println(strings:find("ação😀x", "x"), strings:rfind("ãaã", "ã"), strings:find("abc", "z"));
        io:println(strings:reverse("ação😀"));
        io:println(strings:chars("aç😀"));
        io:println(strings:is_empty(""), strings:is_empty("a"));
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
        io:println(strings:split("a,,b", ","), strings:split("abc", ","), strings:split("a--b", "--"));
        io:println(strings:join(["a", "b", "c"], ", "), strings:join([], "-"));
        io:println(strings:lines("a\r\nb\nc\n"), strings:lines(""), strings:lines("a\n\nb"));
        io:println(strings:words("  one\ttwo \n three  "), strings:words("   "));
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
    let err = strings_err("strings_join_int", r#"strings:join(["a", 1], ",");"#);

    assert!(
        err.contains("strings:join() expected only strings, but item 1 is int: convert it with strings:from(x)"),
        "{err}"
    );
}

#[test]
fn transformations() {
    let out = strings_ok(
        "strings_transform",
        r#"
        io:println(strings:upper("ação"), strings:lower("AÇÃO"));
        io:println("[" .. strings:trim("  a b  ") .. "]", "[" .. strings:trim_start("  a ") .. "]", "[" .. strings:trim_end(" a  ") .. "]");
        io:println(strings:replace("a-b-c", "-", "+"), strings:replace("aaa", "a", "bb"), strings:replace("abc", "x", "y"));
        io:println(strings:repeat("ab", 3), "[" .. strings:repeat("x", 0) .. "]");
        io:println(strings:starts_with("fire", "fi"), strings:ends_with("fire", "re"), strings:contains("fire", "ir"), strings:contains("fire", "x"));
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
        io:println(strings:pad_start("7", 3, "0"), strings:pad_end("ab", 4, "."), strings:pad_start("ação", 6, "ç"));
        io:println(strings:pad_start("long", 2, " "), strings:pad_end("long", 4, " "));
        "#,
    );

    assert_eq!(out, "007 ab.. ççação\nlong long\n");

    let err = strings_err("strings_pad_fill", r#"strings:pad_start("a", 3, "ab");"#);
    assert!(
        err.contains("strings:pad_start() expected a fill of exactly 1 character, got \"ab\""),
        "{err}"
    );
}

#[test]
fn parsing() {
    let out = strings_ok(
        "strings_parse",
        r#"
        io:println(strings:parse_int("42"), strings:parse_int("-7"), strings:parse_int(" 1"), strings:parse_int("1.5"), strings:parse_int(""));
        io:println(strings:parse_uint("7"), strings:parse_uint("-7"), strings:parse_uint("7") is uint);
        io:println(strings:parse_float("2.5"), strings:parse_float("-1e3"), strings:parse_float("x"), strings:parse_float("2.5") is f64);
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
        io:println(strings:bytes("aç"));
        io:println(strings:from_bytes(strings:bytes("ação")));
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
    let err = strings_err("strings_slice_range", r#"strings:slice("ação", 0, 5);"#);
    assert!(
        err.contains("strings:slice() index 5 is out of range for a string of 4 characters"),
        "{err}"
    );

    let err = strings_err("strings_slice_order", r#"strings:slice("abc", 2, 1);"#);
    assert!(
        err.contains("strings:slice() start 2 is after end 1"),
        "{err}"
    );

    let err = strings_err("strings_slice_negative", r#"strings:slice("abc", -1, 1);"#);
    assert!(
        err.contains("strings:slice() expected a non-negative int as argument 2, got -1"),
        "{err}"
    );
}

#[test]
fn empty_separator_errors() {
    let err = strings_err("strings_split_empty", r#"strings:split("abc", "");"#);
    assert!(
        err.contains("strings:split() cannot split on an empty separator: use strings:chars(s)"),
        "{err}"
    );

    let err = strings_err(
        "strings_replace_empty",
        r#"strings:replace("abc", "", "x");"#,
    );
    assert!(
        err.contains("strings:replace() cannot replace an empty string"),
        "{err}"
    );
}

#[test]
fn wrong_argument_type() {
    let err = strings_err("strings_len_int", "strings:len(5);");

    assert!(
        err.contains("strings:len() expected a string as argument 1, got int"),
        "{err}"
    );
}
