//! The methods of built-in values.

mod common;

use std::time::Duration;

use axol::execute::{AxolRunOptions, AxolTarget, execute_with_env};
use axol::project::load_project;
use fire::prelude::*;

use common::*;

fn ok(name: &str, body: &str) -> String {
    run_ok(name, &program(&["io"], body))
}

/// Runs each `(expression, expected)` in one program, printing one a line.
fn check(name: &str, declarations: &str, cases: &[(&str, &str)]) {
    let mut source = format!("import(\"io\") as io;\n{declarations}\nfunc main() {{\n");

    for (expression, _) in cases {
        source.push_str(&format!("    io:println({expression});\n"));
    }

    source.push_str("}\n");

    let out = run_ok(name, &source);
    let lines: Vec<&str> = out.lines().collect();

    assert_eq!(lines.len(), cases.len(), "{out}");

    for (line, (expression, expected)) in lines.iter().zip(cases) {
        assert_eq!(line, expected, "{expression}");
    }
}

/// Runs each `(body, expected error)` in a program of its own.
fn check_errors(name: &str, cases: &[(&str, &str)]) {
    for (body, expected) in cases {
        let error = run_err(name, &program(&["io"], body));

        assert!(
            error.starts_with(&format!("error: {expected}")),
            "{body}\n{error}"
        );
    }
}

/// `v` after each statement, for a const `v` that is not frozen.
fn check_changes(name: &str, cases: &[(&str, &str, &str)]) {
    for (value, statement, expected) in cases {
        let out = ok(
            name,
            &format!("const v = {value};\nio:println({statement}, v);"),
        );

        assert_eq!(out, format!("{expected}\n"), "{value} {statement}");
    }
}

// ---------------------------------------------------------------- vec

#[test]
fn vec_access() {
    check(
        "vec-access",
        "",
        &[
            ("[1, 2].len(), [].len(), [1].len() is int", "2 0 true"),
            ("[1].is_empty(), [].is_empty()", "false true"),
            ("[1, 2].first(), [].first()", "1 nil"),
            ("[1, 2].last(), [].last()", "2 nil"),
        ],
    );
}

#[test]
fn vec_changes_work_on_a_const_that_is_not_frozen() {
    check_changes(
        "vec-changes",
        &[
            ("[1]", "v.push(2)", "nil [1, 2]"),
            ("[]", "v.push([])", "nil [[]]"),
            ("[1, 3]", "v.insert(1, 2)", "nil [1, 2, 3]"),
            ("[]", "v.insert(0, 1)", "nil [1]"),
            ("[1, 2]", "v.clear()", "nil []"),
            ("[]", "v.clear()", "nil []"),
            ("[1]", "v.extend([2, 3])", "nil [1, 2, 3]"),
            ("[1, 2]", "v.extend(v)", "nil [1, 2, 1, 2]"),
            ("[]", "v.extend([])", "nil []"),
            ("[3, 1, 2]", "v.sort()", "nil [1, 2, 3]"),
            ("[]", "v.sort()", "nil []"),
            (
                "[1, 2, 3]",
                "v.sort_by(func(a, b) { return a > b; })",
                "nil [3, 2, 1]",
            ),
            ("[]", "v.sort_by(func(a, b) { return a > b; })", "nil []"),
            ("[1, 2, 3]", "v.reverse()", "nil [3, 2, 1]"),
            ("[]", "v.reverse()", "nil []"),
            ("[1, 2]", "v.pop()", "2 [1]"),
            ("[]", "v.pop()", "nil []"),
            ("[1, 2, 3]", "v.remove(0)", "1 [2, 3]"),
        ],
    );
}

#[test]
fn vec_changes_fail_on_a_frozen_vector() {
    for call in [
        "push(1)",
        "insert(0, 1)",
        "insert(9, 1)",
        "clear()",
        "extend([])",
        "sort()",
        "sort_by(func(a, b) { return a < b; })",
        "reverse()",
        "pop()",
        "remove(0)",
    ] {
        for value in ["[1, 2]", "[]"] {
            check_errors(
                "vec-frozen",
                &[(
                    &format!("var v = {value}.freeze();\nv.{call};"),
                    "cannot modify a frozen vector\n",
                )],
            );
        }
    }
}

#[test]
fn vec_new_values() {
    check(
        "vec-new",
        "",
        &[
            (
                "[1, 2, 3].slice(1, 3), [1].slice(1, 1), [].slice(0, 0)",
                "[2, 3] [] []",
            ),
            ("[1, 2].copy(), [].copy()", "[1, 2] []"),
            (
                "[1].concat([2]), [].concat([]), [1].concat([])",
                "[1, 2] [] [1]",
            ),
            (
                r#"["a", "b"].join("-"), "[" .. [].join("-") .. "]""#,
                "a-b []",
            ),
        ],
    );

    // The original does not change; the copy is shallow.
    let out = ok(
        "vec-copy",
        "var v = [[1], 2];\nvar c = v.copy();\nc.push(3);\nc[0].push(9);\nvar j = v.concat(v);\nj.clear();\nio:println(v, c);",
    );
    assert_eq!(out, "[[1, 9], 2] [[1, 9], 2, 3]\n");
}

#[test]
fn vec_search_compares_scalars_by_value_and_the_rest_by_reference() {
    check(
        "vec-search",
        "const inner = [1];\nconst all = [1, 2u, 1.5, \"a\", true, nil, inner];",
        &[
            ("all.contains(1), all.index_of(1)", "true 0"),
            ("all.contains(2u), all.contains(2)", "true false"),
            ("all.index_of(1.5), all.index_of(\"a\")", "2 3"),
            ("all.index_of(true), all.index_of(false)", "4 nil"),
            ("all.index_of(nil), all.contains(nil)", "5 true"),
            ("all.index_of(inner), all.contains([1])", "6 false"),
            ("[].contains(1), [].index_of(nil)", "false nil"),
            (
                "[\"1\"].contains(1), [\"b\", \"a\", \"a\"].index_of(\"a\")",
                "false 1",
            ),
        ],
    );
}

#[test]
fn vec_numbers() {
    check(
        "vec-numbers",
        "import(\"math\") as math;",
        &[
            ("[1, 2, 3].sum(), [].sum(), [1.5, 2.0].sum()", "6 0 3.5"),
            ("[1b, 2b].sum() is byte, [1u].sum() is uint", "true true"),
            ("[3, 1, 2].min(), [3, 1, 2].max()", "1 3"),
            ("[].min(), [].max()", "nil nil"),
            ("[2.5, -1.0].min(), [2.5, -1.0].max()", "-1 2.5"),
            (
                "[1.0f64, math:nan].min(), [math:nan, 1.0f64].max()",
                "NaN NaN",
            ),
        ],
    );

    check_errors(
        "vec-numbers-bad",
        &[
            (
                "[1, 2.5].sum();",
                "sum() expected numbers of one type, but item 0 is int and item 1 is f32",
            ),
            (
                "[\"a\"].min();",
                "min() expected numbers of one type, but item 0 is string",
            ),
            (
                "[true].max();",
                "max() expected numbers of one type, but item 0 is bool",
            ),
            (
                "[255b, 1b].sum();",
                "sum() overflow: the result does not fit in byte",
            ),
            (
                "[9223372036854775807, 1].sum();",
                "sum() overflow: the result does not fit in int",
            ),
        ],
    );
}

#[test]
fn vec_functions() {
    check(
        "vec-functions",
        "func big(x) { return x > 1; }\nfunc double(x) { return x * 2; }\nconst v = [1, 2, 3];\nconst none = [];",
        &[
            (
                "v.transform(double), none.transform(double)",
                "[2, 4, 6] []",
            ),
            ("v.filter(big), none.filter(big)", "[2, 3] []"),
            (
                "v.reduce(10, func(a, x) { return a + x; }), none.reduce(10, big)",
                "16 10",
            ),
            ("v.some(big), none.some(big)", "true false"),
            ("v.all(big), none.all(big)", "false true"),
            ("v.find(big), none.find(big), [1].find(big)", "2 nil nil"),
            ("v", "[1, 2, 3]"),
        ],
    );
}

#[test]
fn extra_arguments_follow_the_items() {
    check(
        "vec-extras",
        "const v = [1, 2, 3];",
        &[
            ("v.filter(func(x, min) { return x > min; }, 1)", "[2, 3]"),
            (
                "v.transform(func(x, a, b) { return x * a + b; }, 10, 5)",
                "[15, 25, 35]",
            ),
            (
                "v.reduce(0, func(acc, x, k) { return acc + x * k; }, 2)",
                "12",
            ),
            ("v.some(func(x, y) { return x == y; }, 3)", "true"),
            ("v.all(func(x, y) { return x < y; }, 3)", "false"),
            ("v.find(func(x, y) { return x > y; }, 1)", "2"),
            (
                "v.filter(func(x, rest...) { return rest.len() == x; }, 7, 8)",
                "[2]",
            ),
        ],
    );

    check_changes(
        "vec-sort-extras",
        &[(
            "[1, 2, 3]",
            "v.sort_by(func(a, b, up) { if up { return a < b; } return a > b; }, false)",
            "nil [3, 2, 1]",
        )],
    );
}

#[test]
fn methods_take_native_functions_and_types() {
    check(
        "vec-callables",
        "import(\"strings\") as strings;\ntype P { var x: int; func __new(x) { return P:{x = x}; } }\nconst v = [1, 2];",
        &[
            ("v.transform(strings:from)", "[\"1\", \"2\"]"),
            ("v.transform(P)", "[object {x = 1}, object {x = 2}]"),
        ],
    );
}

#[test]
fn functions_must_return_a_bool() {
    for call in [
        "v.filter(f)",
        "v.some(f)",
        "v.all(f)",
        "v.find(f)",
        "v.sort_by(f)",
    ] {
        let error = run_err(
            "vec-not-bool",
            &program(
                &[],
                &format!("func f(x) {{ return x; }}\nvar v = [1, 2];\n{call};"),
            ),
        );

        assert!(
            error.contains("() expected its function to return a bool, got int"),
            "{call}: {error}"
        );
    }
}

#[test]
fn sort_orders_numbers_of_one_type_and_strings() {
    check_changes(
        "sort-kinds",
        &[
            ("[2.5, -1.0, 2.0]", "v.sort()", "nil [-1, 2, 2.5]"),
            ("[3b, 1b]", "v.sort()", "nil [1, 3]"),
            (
                "[\"b\", \"é\", \"B\", \"a\"]",
                "v.sort()",
                "nil [\"B\", \"a\", \"b\", \"é\"]",
            ),
            (
                "[import(\"math\"):nan, 2.0f64, import(\"math\"):nan, 1.0f64]",
                "v.sort()",
                "nil [1, 2, NaN, NaN]",
            ),
        ],
    );

    check_errors(
        "sort-bad",
        &[
            (
                "[1, \"a\"].sort();",
                "sort() expected numbers of one type or strings, but item 0 is int and item 1 is string",
            ),
            (
                "[1, 1.5].sort();",
                "sort() expected numbers of one type or strings, but item 0 is int and item 1 is f32",
            ),
            (
                "[true].sort();",
                "sort() expected numbers of one type or strings, but item 0 is bool",
            ),
            (
                "[[1]].sort();",
                "sort() expected numbers of one type or strings, but item 0 is vec",
            ),
        ],
    );
}

#[test]
fn sort_by_is_stable_and_survives_an_inconsistent_function() {
    let out = ok(
        "sort-by",
        r#"
        var pairs = [[1, "a"], [0, "b"], [1, "c"], [0, "d"], [1, "e"]];
        pairs.sort_by(func(a, b) { return a[0] < b[0]; });
        io:println(pairs);

        var v = [];
        for (var i = 0; i < 200; i++) { v.push((i * 37) % 200); }
        v.sort_by(func(a, b) { return true; });
        v.sort_by(func(a, b) { return (a * 31 + b * 17) % 3 == 0; });
        io:println(v.len(), v.sum());

        import("math") as math;
        var f = [2.0f64, math:nan, 1.0f64, math:nan, 0.0f64];
        f.sort_by(func(a, b) { return a < b; });
        io:println(f.len());
        "#,
    );

    assert_eq!(
        out,
        "[[0, \"b\"], [0, \"d\"], [1, \"a\"], [1, \"c\"], [1, \"e\"]]\n200 19900\n5\n"
    );
}

#[test]
fn an_error_in_the_function_is_the_methods_error() {
    let source = r#"
import("io") as io;

func boom(x) { return [1][x + 5]; }
func boom_late(a, b) { if a == 1 | b == 1 { return [][0]; } return a < b; }

func main() {
    const v = [3, 2, 1];

    io:println(try v.transform(boom) else "transform");
    io:println(try v.filter(boom) else "filter");
    io:println(try v.reduce(0, boom) else "reduce");
    io:println(try v.some(boom) else "some");
    io:println(try v.all(boom) else "all");
    io:println(try v.find(boom) else "find");
    io:println(try v.sort_by(boom_late) else "sort_by");
    io:println(v);

    // The function's own `try` still works.
    io:println(v.transform(func(x) { return try boom(x) else x; }));

    v.filter(boom);
}
"#;

    let output = run_source("callback-error", source);

    assert_failure(&output);
    assert_eq!(
        stdout(&output),
        "transform\nfilter\nreduce\nsome\nall\nfind\nsort_by\n[3, 2, 1]\n[3, 2, 1]\n"
    );
    assert_stderr_contains(&output, "error: index out of bounds\n");
    assert_stderr_contains(&output, "in boom at");
    assert_stderr_contains(&output, "in main at");
}

#[test]
fn the_function_can_change_or_freeze_the_vector() {
    let out = ok(
        "callback-changes",
        r#"
        var v = [1, 2, 3];
        io:println(v.transform(func(x, v) { v.clear(); return x; }, v), v);

        v = [1, 2];
        io:println(v.filter(func(x, v) { v.push(x); return true; }, v), v);

        v = [1, 2];
        io:println(v.reduce(0, func(a, x, v) { v.freeze(); return a + x; }, v), v.is_frozen());

        v = [2, 1];
        io:println(try v.sort_by(func(a, b, v) { v.freeze(); return a < b; }, v) else "frozen", v);

        v = [3, 1, 2];
        v.sort_by(func(a, b, v) { v.clear(); return a < b; }, v);
        io:println(v);
        "#,
    );

    assert_eq!(
        out,
        "[1, 2, 3] []\n[1, 2] [1, 2, 1, 2]\n3 true\nfrozen [2, 1]\n[1, 2, 3]\n"
    );
}

#[test]
fn deeply_nested_functions_are_an_error() {
    let out = run_ok(
        "callback-depth",
        r#"
import("io") as io;
func deep(n) {
    if n == 0 { return 0; }
    return [n - 1].reduce(0, func(a, x, f) { return f(x); }, deep);
}
func main() {
    io:println(deep(50), try deep(5000) else "too deep", deep(50));
}
"#,
    );

    assert_eq!(out, "0 too deep 0\n");

    // Recursion that never ends, too.
    let error = run_err(
        "callback-endless",
        "func f(x) { return [x].all(f); }\nfunc main() { f(1); }\n",
    );
    assert!(
        error.starts_with("error: stack overflow: too many calls are waiting to return\n"),
        "{error}"
    );
}

/// The collector runs while the function does (importing a file runs the
/// scheduler), with nothing but the method holding the items and results.
#[test]
fn values_held_by_a_method_survive_the_garbage_collector() {
    let files: Vec<(String, String)> = (0..6)
        .map(|i| {
            (
                format!("src/m{i}.fire"),
                "func spin() { var i = 0; while i < 50 { i++; } return i; }\nvar x = spin();\n"
                    .to_string(),
            )
        })
        .chain([(
            "src/main.fire".to_string(),
            r#"
import("strings") as strings;

func collect(v) { v.clear(); }

func load(i) {
    if i == 0 { return import("/m0"):x; }
    if i == 1 { return import("/m1"):x; }
    if i == 2 { return import("/m2"):x; }
    if i == 3 { return import("/m3"):x; }
    if i == 4 { return import("/m4"):x; }
    return import("/m5"):x;
}

func fresh() { return [["a", "x"].join(""), ["b", "x"].join(""), ["c", "x"].join("")]; }

func check(ok) { if !ok { var wrong = 1 / 0; } }

func main() {
    var n = [0];

    var v = fresh();
    var mapped = v.transform(func(x, v, n) { v.clear(); load(n[0]); n[0]++; return x .. "!"; }, v, n);
    check(mapped.join(",") == "ax!,bx!,cx!");

    v = fresh();
    var all = v.reduce([""].join(""), func(acc, x, v, n) {
        v.clear();
        var next = acc .. x;
        if n[0] < 5 { load(n[0]); n[0]++; }
        return next;
    }, v, n);
    check(all == "axbxcx");

    v = fresh();
    v.sort_by(func(a, b, v) { v.clear(); load(5); return a[0] == "c"; }, v);
    check(v.join(",") == "cx,ax,bx");
}
"#
            .to_string(),
        )])
        .collect();

    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, source)| (path.as_str(), source.as_str()))
        .collect();
    let root = write_project("callback-gc", &refs);

    let mut fire = FireEnv::new();
    fire.set_garbage_collector_interval(Duration::ZERO);

    let result = execute_with_env(
        fire,
        &AxolTarget::Project(load_project(&root).unwrap()),
        &AxolRunOptions::default(),
    );

    assert!(result.is_ok(), "{}", result.unwrap_err());
}

#[test]
fn vec_arguments_are_checked() {
    check_errors(
        "vec-bad",
        &[
            ("[1].len(1);", "len() takes no arguments"),
            ("[1].is_empty(1);", "is_empty() takes no arguments"),
            ("[1].first(1);", "first() takes no arguments"),
            ("[1].last(1);", "last() takes no arguments"),
            ("[1].push();", "push() expected 1 argument, got 0"),
            ("[1].push(1, 2);", "push() expected 1 argument, got 2"),
            ("[1].insert(1);", "insert() expected 2 arguments, got 1"),
            (
                "[1].insert(\"a\", 2);",
                "insert() expected an int as argument 1, got string",
            ),
            (
                "[1].insert(0u, 2);",
                "insert() expected an int as argument 1, got uint",
            ),
            (
                "[1].insert(-1, 2);",
                "insert() expected a non-negative int as argument 1, got -1",
            ),
            (
                "[1].insert(2, 2);",
                "insert() index 2 is out of range for a vec of 1 items",
            ),
            (
                "[1].remove(1);",
                "remove() index 1 is out of range for a vec of 1 items",
            ),
            (
                "[].remove(0);",
                "remove() index 0 is out of range for a vec of 0 items",
            ),
            ("[1].clear(1);", "clear() takes no arguments"),
            (
                "[1].extend(1);",
                "extend() expected a vec as argument 1, got int",
            ),
            ("[1].sort(1);", "sort() takes no arguments"),
            (
                "[1].sort_by();",
                "sort_by() expected at least 1 argument, got 0",
            ),
            ("[1].reverse(1);", "reverse() takes no arguments"),
            ("[1].pop(1);", "pop() takes no arguments"),
            ("[1].slice(0);", "slice() expected 2 arguments, got 1"),
            (
                "[1].slice(0, 2);",
                "slice() index 2 is out of range for a vec of 1 items",
            ),
            ("[1, 2].slice(2, 1);", "slice() start 2 is after end 1"),
            ("[1].copy(1);", "copy() takes no arguments"),
            (
                "[1].concat(\"a\");",
                "concat() expected a vec as argument 1, got string",
            ),
            (
                "[\"a\"].join(1);",
                "join() expected a string as argument 1, got int",
            ),
            ("[1].contains();", "contains() expected 1 argument, got 0"),
            ("[1].index_of();", "index_of() expected 1 argument, got 0"),
            ("[1].sum(1);", "sum() takes no arguments"),
            ("[1].min(1);", "min() takes no arguments"),
            ("[1].max(1);", "max() takes no arguments"),
            (
                "[].transform(3);",
                "transform() expected a function as argument 1, got int",
            ),
            (
                "[].filter(nil);",
                "filter() expected a function as argument 1, got nil",
            ),
            (
                "[].reduce(0);",
                "reduce() expected at least 2 arguments, got 1",
            ),
            (
                "[].reduce(0, 1);",
                "reduce() expected a function as argument 2, got int",
            ),
            (
                "[].some(1);",
                "some() expected a function as argument 1, got int",
            ),
            (
                "[].all(1);",
                "all() expected a function as argument 1, got int",
            ),
            (
                "[].find(1);",
                "find() expected a function as argument 1, got int",
            ),
            (
                "[].sort_by(int);",
                "sort_by() expected a function as argument 1, got type",
            ),
            ("[].freeze(1);", "freeze() takes no arguments"),
            ("[].is_frozen(1);", "is_frozen() takes no arguments"),
        ],
    );
}

#[test]
fn spread_calls() {
    let out = ok(
        "spread",
        "var v = [1, 3];\nvar args = [1, 2];\nv.insert(args...);\nio:println(v, v.slice(args...), \"abc\".replace([\"b\", \"x\"]...));",
    );

    assert_eq!(out, "[1, 2, 3] [2] axc\n");
}

// ---------------------------------------------------------------- string

/// Values are covered by `tests/strings.rs`, from when these were functions.
#[test]
fn string_methods_on_empty_strings_and_consts() {
    check(
        "string-empty",
        "const s = \"Ab\";",
        &[
            ("\"\".len(), \"\".byte_len(), \"\".is_empty()", "0 0 true"),
            (
                "\"\".trim() .. \"\".trim_start() .. \"\".trim_end() .. \"\".upper() .. \"\".lower() .. \"\".reverse() .. \".\"",
                ".",
            ),
            (
                "\"\".split(\",\"), \"\".lines(), \"\".words(), \"\".chars(), \"\".bytes()",
                "[\"\"] [] [] [] []",
            ),
            (
                "\"\".contains(\"\"), \"\".starts_with(\"a\"), \"\".ends_with(\"\")",
                "true false true",
            ),
            (
                "\"\".find(\"a\"), \"\".rfind(\"a\"), \"\".replace(\"a\", \"b\") .. \".\"",
                "nil nil .",
            ),
            ("\"\".repeat(3) .. \"\".slice(0, 0) .. \".\"", "."),
            ("\"\".pad_start(2, \"x\"), \"\".pad_end(2, \"x\")", "xx xx"),
            (
                "\"\".parse_int(), \"\".parse_uint(), \"\".parse_float()",
                "nil nil nil",
            ),
            ("s.upper(), s.lower(), s.reverse(), s", "AB ab bA Ab"),
            (
                "s.freeze(), s.is_frozen(), \"\".is_frozen()",
                "Ab true true",
            ),
        ],
    );
}

#[test]
fn string_arguments_are_checked() {
    for name in [
        "len",
        "byte_len",
        "is_empty",
        "trim",
        "trim_start",
        "trim_end",
        "upper",
        "lower",
        "reverse",
        "lines",
        "words",
        "chars",
        "bytes",
        "parse_int",
        "parse_uint",
        "parse_float",
        "freeze",
        "is_frozen",
    ] {
        check_errors(
            "string-no-args",
            &[(
                &format!("\"a\".{name}(1);"),
                &format!("{name}() takes no arguments"),
            )],
        );
    }

    for name in [
        "split",
        "contains",
        "starts_with",
        "ends_with",
        "find",
        "rfind",
    ] {
        check_errors(
            "string-one-arg",
            &[
                (
                    &format!("\"a\".{name}();"),
                    &format!("{name}() expected 1 argument, got 0"),
                ),
                (
                    &format!("\"a\".{name}(1);"),
                    &format!("{name}() expected a string as argument 1, got int"),
                ),
            ],
        );
    }

    check_errors(
        "string-bad",
        &[
            (
                "\"a\".replace(\"a\");",
                "replace() expected 2 arguments, got 1",
            ),
            (
                "\"a\".repeat(\"a\");",
                "repeat() expected an int as argument 1, got string",
            ),
            (
                "\"a\".repeat(-1);",
                "repeat() expected a non-negative int as argument 1, got -1",
            ),
            (
                "\"ab\".repeat(9223372036854775807);",
                "repeat() result is too large",
            ),
            (
                "\"ab\".repeat(4611686018427387904);",
                "repeat() result is too large",
            ),
            (
                "\"a\".pad_start(9223372036854775807, \"é\");",
                "pad_start() result is too large",
            ),
            (
                "\"a\".pad_end(3, 1);",
                "pad_end() expected a string as argument 2, got int",
            ),
            (
                "\"a\".slice(0u, 1);",
                "slice() expected an int as argument 1, got uint",
            ),
            (
                "var s = \"ab\";\ns[0] = \"x\";",
                "strings are immutable: build a new one with '..'",
            ),
        ],
    );
}

// ---------------------------------------------------------------- map

#[test]
fn map_reads() {
    check(
        "map-reads",
        "const m = {\"b\" = 1, \"a\" = nil, 3 = [2]};\nconst none = {};",
        &[
            ("m.values(), none.values()", "[1, nil, [2]] []"),
            (
                "m.get(\"b\"), m.get(\"z\"), m.get(\"z\", 7), none.get(1)",
                "1 nil 7 nil",
            ),
            ("m.get(\"a\", 7), m.get(3), m.get(3u, \"no\")", "nil [2] no"),
            ("m.is_empty(), none.is_empty()", "false true"),
            (
                "m.copy(), none.copy()",
                "{\"b\" = 1, \"a\" = nil, 3 = [2]} {}",
            ),
            ("m.len(), m.keys(), m.has(3)", "3 [\"b\", \"a\", 3] true"),
        ],
    );
}

#[test]
fn map_changes() {
    check_changes(
        "map-changes",
        &[
            ("{\"a\" = 1}", "v.clear()", "nil {}"),
            ("{}", "v.clear()", "nil {}"),
            (
                "{\"b\" = 1, \"a\" = 2}",
                "v.merge({\"c\" = 3, \"b\" = 9})",
                "nil {\"b\" = 9, \"a\" = 2, \"c\" = 3}",
            ),
            ("{\"a\" = 1}", "v.merge(v)", "nil {\"a\" = 1}"),
            ("{}", "v.merge({})", "nil {}"),
        ],
    );

    let out = ok(
        "map-copy",
        "var m = {\"a\" = [1]};\nvar c = m.copy();\nc[\"b\"] = 2;\nc[\"a\"].push(9);\nm.values().clear();\nio:println(m, c);\nm.clear();\nm[\"z\"] = 1;\nio:println(m, m.keys());",
    );
    assert_eq!(
        out,
        "{\"a\" = [1, 9]} {\"a\" = [1, 9], \"b\" = 2}\n{\"z\" = 1} [\"z\"]\n"
    );
}

#[test]
fn map_errors() {
    for call in ["clear()", "merge({})", "merge({1 = 2})", "remove(1)"] {
        for value in ["{1 = 1}", "{}"] {
            check_errors(
                "map-frozen",
                &[(
                    &format!("var m = {value}.freeze();\nm.{call};"),
                    "cannot modify a frozen map\n",
                )],
            );
        }
    }

    check_errors(
        "map-bad",
        &[
            (
                "var m = {};\nm.get();",
                "get() expected 1 to 2 arguments, got 0",
            ),
            ("var m = {};\nm.get([1]);", "invalid map key: "),
            (
                "var m = {};\nm.merge([1]);",
                "merge() expected a map as argument 1, got vec",
            ),
            ("var m = {};\nm.values(1);", "values() takes no arguments"),
            (
                "var m = {};\nm.is_empty(1);",
                "is_empty() takes no arguments",
            ),
            ("var m = {};\nm.clear(1);", "clear() takes no arguments"),
            ("var m = {};\nm.copy(1);", "copy() takes no arguments"),
            ("var m = {};\nm.push(1);", "push() is not supported for map"),
            (
                "var m = {1 = 1, 2 = 2};\nfor each k, v in m { m.clear(); m[3] = 3; m[4] = 4; }",
                "invalid iteration: ",
            ),
        ],
    );
}

// ---------------------------------------------------------------- object, type, module

#[test]
fn names_of_objects_types_and_modules() {
    check(
        "names",
        "type P { var y: int; var x: int; func sum(self) { return self.x + self.y; } }\ntype E { }\nmod m { var b = 1; const a = 2; func f() { } }\nmod empty { }",
        &[
            ("P:{x = 1}.keys(), P:{x = 1}.len()", "[\"x\", \"y\"] 2"),
            ("E:{}.keys(), E:{}.len()", "[] 0"),
            ("P.keys(), P.len()", "[\"sum\", \"x\", \"y\"] 3"),
            ("int.keys(), int.len()", "[] 0"),
            ("m.keys(), m.len()", "[\"a\", \"b\", \"f\"] 3"),
            ("empty.keys(), empty.len()", "[] 0"),
        ],
    );
}

#[test]
fn user_fields_win_over_methods() {
    check(
        "user-fields",
        "type T { var len: int; const keys = [\"mine\"]; func push(self, x) { return self.len + x; } func freeze(self) { return \"mine\"; } }\nmod m { const len = 5; func keys() { return \"mine\"; } }",
        &[
            ("T:{len = 7}.len, T:{}.keys", "7 [\"mine\"]"),
            ("T:{len = 7}.push(1), T:{}.freeze()", "8 mine"),
            ("T:{}.is_frozen()", "false"),
            ("T.keys, m.len, m.keys()", "[\"mine\"] 5 mine"),
        ],
    );
}

#[test]
fn unsupported_receivers() {
    check_errors(
        "unsupported",
        &[
            ("\"abc\".push(1);", "push() is not supported for string"),
            ("[1].trim();", "trim() is not supported for vec"),
            ("[1].get(0);", "get() is not supported for vec"),
            ("[1].state();", "state() is not supported for vec"),
            ("io.freeze();", "freeze() is not supported for module"),
            ("int.is_frozen();", "is_frozen() is not supported for type"),
            ("main.len();", "len() is not supported for function"),
            (
                "type T { }\nT:{}.push(1);",
                "push() is not supported for object",
            ),
            (
                "var f = [1].push;\nf(1);",
                "push() is not supported for int",
            ),
            ("var f = [1].push;\nf();", "push() is not supported for nil"),
            ("[1].nope();", "attribute not found: 'nope'"),
        ],
    );
}

#[test]
fn thread_methods_still_work() {
    let out = run_ok(
        "thread-methods",
        &program(
            &["io", "threads"],
            r#"
            func slow(x) { threads:sleep(10); return x; }
            const t = threads:spawn(slow, [3]);
            io:println(t.get(), t.get("not yet"), t.is_finished());
            t.join();
            io:println(t.get(), t.state(), t.join().len());
            "#,
        ),
    );

    assert_eq!(out, "nil not yet false\n[3] finished 1\n");
}

// ---------------------------------------------------------------- freeze

#[test]
fn freeze_works_on_a_global_and_returns_the_value() {
    let source = r#"
import("io") as io;

type P { var x: int; var tags: vec; }

const CORES = ["azul", "verde"].freeze();
const MAPA = {"a" = [1]}.freeze();
var ponto = P:{x = 1, tags = ["t"]}.freeze();

func main() {
    io:println(CORES, MAPA, ponto.x);
    io:println(CORES.is_frozen(), MAPA.is_frozen(), ponto.is_frozen());
    io:println([].is_frozen(), {}.is_frozen(), P:{}.is_frozen());

    // Deep, and through every name.
    io:println(MAPA["a"].is_frozen(), ponto.tags.is_frozen());
    var v = [[1]];
    var same = v.freeze();
    io:println([v].contains(same), v[0].is_frozen(), v.freeze().is_frozen());

    // `var` still names another value.
    ponto = P:{x = 2};
    ponto.x = 3;
    io:println(ponto.x);

    // A cycle.
    var c = [];
    c.push(c);
    io:println(c.freeze().is_frozen());

    // Reading methods work on frozen values.
    io:println(CORES.len(), CORES.join("+"), MAPA.get("a"), CORES.contains("azul"));
}
"#;

    assert_eq!(
        run_ok("freeze", source),
        "[\"azul\", \"verde\"] {\"a\" = [1]} 1\n\
         true true true\n\
         false false false\n\
         true true\n\
         true true true\n\
         3\n\
         true\n\
         2 azul+verde [1] true\n"
    );
}

#[test]
fn writing_to_a_frozen_value_fails() {
    check_errors(
        "freeze-writes",
        &[
            (
                "var v = [1].freeze();\nv[0] = 2;",
                "cannot modify a frozen vector\n",
            ),
            (
                "var v = [[1]].freeze();\nv[0].push(2);",
                "cannot modify a frozen vector\n",
            ),
            (
                "var m = {1 = 1}.freeze();\nm[1] = 2;",
                "cannot modify a frozen map\n",
            ),
            (
                "type P { var x: int; }\nvar p = P:{x = 1}.freeze();\np.x = 2;",
                "cannot modify a frozen object\n",
            ),
        ],
    );
}

#[test]
fn new_containers_from_frozen_ones_are_not_frozen() {
    let out = ok(
        "freeze-copies",
        r#"
        const v = [[1], [2]].freeze();
        const same = func(x) { return x; };

        for each c in [v.copy(), v.slice(0, 2), v.concat([]), v.transform(same), v.filter(func(x) { return true; })] {
            c.push(0);
            io:println(c.is_frozen(), c.len(), c[0].is_frozen(), try c[0].push(9) else "frozen");
        }

        const m = {"a" = [1]}.freeze();
        const c = m.copy();
        c["b"] = 2;
        io:println(c.is_frozen(), c["a"].is_frozen(), m.values().is_frozen(), v.len());
        "#,
    );

    assert_eq!(
        out,
        format!("{}false true false 2\n", "false 3 true frozen\n".repeat(5))
    );
}
