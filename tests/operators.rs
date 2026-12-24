//! Operators on objects: the methods `__add`, `__equal` and the others.

mod common;

use common::*;

/// Runs `body` in `main` after `declarations`; returns stdout.
fn ok(name: &str, declarations: &str, body: &str) -> String {
    run_ok(name, &source(declarations, body))
}

fn err(name: &str, declarations: &str, body: &str) -> String {
    run_err(name, &source(declarations, body))
}

fn source(declarations: &str, body: &str) -> String {
    format!("import(\"io\") as io;\n{declarations}\nfunc main() {{\n{body}\n}}\n")
}

const BINARY: [(&str, &str); 14] = [
    ("+", "__add"),
    ("-", "__subtract"),
    ("*", "__multiply"),
    ("/", "__divide"),
    ("**", "__power"),
    ("%", "__remainder"),
    ("..", "__concat"),
    ("&", "__and"),
    ("|", "__or"),
    ("<", "__less"),
    ("<=", "__less_equal"),
    (">", "__greater"),
    (">=", "__greater_equal"),
    ("==", "__equal"),
];

const UNARY: [(&str, &str); 2] = [("-", "__negate"), ("!", "__not")];

const VEC2: &str = r#"
type Vec2 {
    var x; var y;
    func __new(x, y) { return Vec2:{x = x, y = y}; }
    func __add(self, other) { return Vec2(self.x + other.x, self.y + other.y); }
    func __subtract(self, n) { return Vec2(self.x - n, self.y - n); }
    func __multiply(self, n) { return Vec2(self.x * n, self.y * n); }
    func __string(self) { return "(" .. (self.x as string) .. ", " .. (self.y as string) .. ")"; }
}
"#;

#[test]
fn each_binary_operator_runs_its_method() {
    let mut methods = String::new();
    let mut body = String::from("var a = T:{n = 1};\nvar b = T:{n = 2};\n");
    let mut expected = String::new();

    for (symbol, method) in BINARY {
        // `==` needs a bool; the others give back anything.
        let result = match method {
            "__equal" => "true".to_string(),
            _ => format!("[\"{method}\", self.n, other.n]"),
        };

        methods.push_str(&format!(
            "func {method}(self, other) {{ io:println(\"{method}\", self.n, other.n); return {result}; }}\n"
        ));
        body.push_str(&format!("io:println(a {symbol} b);\n"));
        expected.push_str(&format!("{method} 1 2\n"));
        expected.push_str(&match method {
            "__equal" => "true\n".to_string(),
            _ => format!("[\"{method}\", 1, 2]\n"),
        });
    }

    let declarations = format!("type T {{\nvar n;\n{methods}}}");

    assert_eq!(ok("op-binary", &declarations, &body), expected);
}

#[test]
fn each_unary_operator_runs_its_method() {
    let out = ok(
        "op-unary",
        "type T { var n; func __negate(self) { return [\"negate\", self.n]; } func __not(self) { return [\"not\", self.n]; } }",
        "var a = T:{n = 1};\nio:println(-a, !a);",
    );

    assert_eq!(out, "[\"negate\", 1] [\"not\", 1]\n");
}

#[test]
fn a_missing_method_is_an_error() {
    const EMPTY: &str = "type T { var n; }";
    const OBJECTS: &str = "var a = T:{n = 1};\nvar b = T:{n = 2};\n";

    for (symbol, method) in BINARY.into_iter().filter(|(symbol, _)| *symbol != "==") {
        let error = err(
            "op-missing",
            EMPTY,
            &format!("{OBJECTS}var c = a {symbol} b;"),
        );
        let expected = format!(
            "cannot apply '{symbol}' to object and object: the left type has no {method}\n"
        );
        assert!(error.contains(&expected), "{expected}\n{error}");
    }

    for (symbol, method) in UNARY {
        let error = err(
            "op-missing-unary",
            EMPTY,
            &format!("{OBJECTS}var c = {symbol}a;"),
        );
        let expected =
            format!("cannot apply unary '{symbol}' to object: the type has no {method}\n");
        assert!(error.contains(&expected), "{expected}\n{error}");
    }
}

#[test]
fn a_method_that_is_not_a_function_is_an_error() {
    for (symbol, method) in BINARY.into_iter().chain([("!=", "__equal")]) {
        let error = err(
            "op-not-function",
            &format!("type T {{ var {method}; }}"),
            &format!("var a = T:{{{method} = 1}};\nvar c = a {symbol} a;"),
        );
        let expected = format!("error: '{method}' must be a function\n");
        assert!(error.starts_with(&expected), "{expected}\n{error}");
    }
}

/// The hooks also get the operands that are not objects.
#[test]
fn errors_without_objects_keep_their_hints() {
    for (expression, expected) in [
        (
            "\"a\" + \"b\"",
            "cannot apply '+' to string and string; concatenate strings with '..'\n",
        ),
        (
            "\"a\" .. 1",
            "cannot apply '..' to string and int; '..' concatenates strings, convert other values with 'as string'\n",
        ),
        ("[1] - [2]", "cannot apply '-' to vector and vector\n"),
        (
            "one & one",
            "cannot apply '&' to int and int; '&' and '|' only combine bools",
        ),
        ("one < \"a\"", "cannot apply '<' to int and string\n"),
        (
            "!one",
            "cannot apply unary '!' to int; '!' only negates bools, compare instead",
        ),
        (
            "-[1]",
            "cannot apply unary '-' to vector; unary '-' only negates int, f32 and f64\n",
        ),
        ("one + 1.5", "cannot apply '+' to int and f32"),
        ("one == \"a\"", "cannot compare int and string with '=='"),
    ] {
        let error = err(
            "op-hints",
            "",
            &format!("var one = 1;\nvar c = {expression};"),
        );
        assert!(
            error.contains(expected),
            "{expression}: {expected}\n{error}"
        );
    }
}

#[test]
fn only_the_left_operand_is_asked() {
    assert_eq!(
        ok("op-right", VEC2, "io:println(Vec2(1, 2) * 3);"),
        "(3, 6)\n"
    );

    let error = err("op-left", VEC2, "io:println(3 * Vec2(1, 2));");
    assert!(
        error.contains("cannot apply '*' to int and object: the left type has no __multiply\n"),
        "{error}"
    );
}

#[test]
fn subtypes_inherit_and_replace_methods() {
    let declarations = r#"
type A {
    var n;
    func __add(self, other) { return self.n + other.n; }
    func __less(self, other) { return self.n < other.n; }
    func __equal(self, other) { return self.n == other.n; }
}
type B : A { func __add(self, other) { return "B"; } }
"#;

    assert_eq!(
        ok(
            "op-inherit",
            declarations,
            "var a = A:{n = 1};\nvar b = B:{n = 2};\nio:println(a + b, b + a, b < a, a < b, b == b, b != a);",
        ),
        "3 B false true true true\n"
    );
}

#[test]
fn compound_assignment_and_increment() {
    let out = ok(
        "op-compound",
        VEC2,
        r#"var v = Vec2(1, 2);
var before = v;
v += Vec2(10, 10);
v *= 2;
io:println(v, before);
v--;
io:println(v);
var all = [Vec2(1, 1)];
all[0] += Vec2(1, 2);
io:println(all);"#,
    );
    assert_eq!(out, "(22, 24) (1, 2)\n(21, 23)\n[(2, 3)]\n");

    // `x++` is `x + 1`.
    let out = ok(
        "op-increment",
        "type T { var n; func __add(self, k) { return T:{n = self.n + k}; } }",
        "var t = T:{n = 1};\nt++;\nio:println(t.n);",
    );
    assert_eq!(out, "2\n");
}

#[test]
fn an_error_inside_the_method_goes_up() {
    let declarations = "type T { var n; func __add(self, o) { throw(\"broken\"); } func __equal(self, o) { throw(\"no equal\"); } }\nfunc sum(a) { return a + a; }\nfunc same(a) { return a != a; }";

    let error = err("op-throw", declarations, "sum(T:{n = 1});");
    assert!(error.starts_with("error: broken\n"), "{error}");

    for call in ["in T.__add at", "in sum at", "in main at"] {
        assert!(error.contains(call), "{call}\n{error}");
    }

    let error = err("op-throw-equal", declarations, "same(T:{n = 1});");
    assert!(error.starts_with("error: no equal\n"), "{error}");

    assert_eq!(
        ok(
            "op-throw-try",
            declarations,
            "var t = T:{n = 1};\nio:println(try sum(t) else 0, try same(t) else 1, try sum(t));",
        ),
        "0 1 nil\n"
    );
}

const POINT: &str = r#"
type P {
    var x;
    func __equal(self, other) { io:print("asked "); return other impls P && self.x == other.x; }
}
type Plain { var x; }
"#;

#[test]
fn equal_decides_both_operators() {
    assert_eq!(
        ok(
            "op-equal",
            POINT,
            r#"var a = P:{x = 1};
var b = P:{x = 1};
var c = P:{x = 2};
io:println(a == b);
io:println(a != b);
io:println(a == c);
io:println(a != c);
// The right side can be anything.
io:println(a == 1);
io:println(a != [1]);"#,
        ),
        "asked true\nasked false\nasked false\nasked true\nasked false\nasked true\n"
    );
}

#[test]
fn nil_never_reaches_equal() {
    assert_eq!(
        ok(
            "op-equal-nil",
            POINT,
            "var a = P:{x = 1};\nio:println(a == nil, a != nil, nil == a, nil != a);",
        ),
        "false true false true\n"
    );
}

#[test]
fn without_equal_objects_are_compared_by_identity() {
    assert_eq!(
        ok(
            "op-identity",
            POINT,
            r#"var a = Plain:{x = 1};
var same = a;
io:println(a == same, a != same, a == Plain:{x = 1}, a != Plain:{x = 1});
// Only the left one is asked.
io:println(a == P:{x = 1}, [1] == [1]);"#,
        ),
        "true false false true\nfalse false\n"
    );

    let error = err("op-identity-kinds", POINT, "var c = Plain:{x = 1} == 1;");
    assert!(
        error.contains("cannot compare object and int with '=='"),
        "{error}"
    );
}

#[test]
fn equal_must_return_a_bool() {
    for symbol in ["==", "!="] {
        let error = err(
            "op-equal-bool",
            "type T { var n; func __equal(self, other) { return 1; } }",
            &format!("var t = T:{{n = 1}};\nvar c = t {symbol} t;"),
        );
        assert!(
            error.starts_with("error: __equal must return a bool, got int\n"),
            "{error}"
        );
    }
}

#[test]
fn contains_and_index_of_do_not_use_equal() {
    assert_eq!(
        ok(
            "op-equal-contains",
            POINT,
            "var a = P:{x = 1};\nvar v = [a];\nio:println(v.contains(P:{x = 1}), v.index_of(P:{x = 1}), v.contains(a));",
        ),
        "false nil true\n"
    );
}

/// Fire calls the method itself, so its own limit of calls applies.
#[test]
fn endless_recursion_in_an_operator_is_an_error() {
    let declarations = "type T { var n; func __add(self, o) { return self + o; } func __equal(self, o) { return self == o; } }\nfunc add(t) { return t + t; }\nfunc equal(t) { return t != t; }";

    for function in ["add", "equal"] {
        let error = err(
            "op-endless",
            declarations,
            &format!("{function}(T:{{n = 1}});"),
        );
        assert!(
            error.starts_with("error: stack overflow: too many calls are waiting to return\n"),
            "{error}"
        );
    }

    assert_eq!(
        ok(
            "op-endless-try",
            declarations,
            "var t = T:{n = 1};\nio:println(try add(t) else \"add\", try equal(t) else \"equal\");",
        ),
        "add equal\n"
    );
}

#[test]
fn a_library_exports_its_operators() {
    let output = run_axol(&["test"], &examples_dir().join("libraries/vec2"));
    assert_clean_success(&output);
    assert_stdout_contains(&output, "::test_plus\n");
}

/// `match` compares with `==`: the value being matched is the left operand.
#[test]
fn match_uses_equal() {
    assert_eq!(
        ok(
            "op-match",
            "type P { var x; func __equal(self, o) { io:println(\"asked\", self.x); return self.x == o.x; } }",
            r#"var one = P:{x = 1};
match P:{x = 2} {
    one { io:println("one"); }
    P:{x = 2} { io:println("two"); }
}"#,
        ),
        "asked 2\nasked 2\ntwo\n"
    );
}
