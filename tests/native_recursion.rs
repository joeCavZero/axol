//! Recursion through native code uses the native stack: it must end in an
//! error that `try` catches, never in a crash of the process. These run the
//! binary of the current profile; in debug each call takes more stack.

mod common;

use common::*;

const OVERFLOW: &str = "error: stack overflow: too many calls are waiting to return\n";

const IMPORTS: &str = "import(\"io\") as io;\nimport(\"strings\") as strings;\n";

/// `run()` recurses forever: it fails, and a `try` around it goes on, with
/// the counter of calls back where it was.
fn assert_overflows(name: &str, declarations: &str) {
    let error = run_err(
        name,
        &format!("{IMPORTS}{declarations}\nfunc main() {{ run(); }}\n"),
    );
    assert!(error.starts_with(OVERFLOW), "{error}");

    let out = run_ok(
        name,
        &format!(
            "{IMPORTS}{declarations}\nfunc nested(x) {{ if x == 0 {{ return 0; }} return [x - 1].transform(nested)[0]; }}\nfunc main() {{\n    for (var i = 0; i < 3; i += 1) {{ io:println(try run() else \"caught\"); }}\n    io:println(nested(99));\n}}\n"
        ),
    );
    assert_eq!(out, "caught\ncaught\ncaught\n0\n");
}

#[test]
fn a_constructor_that_calls_itself() {
    assert_overflows(
        "native-new",
        "type P { var x; func __new(x) { return P(x); } }\nfunc run() { return P(1); }",
    );
}

#[test]
fn a_string_method_that_prints_itself() {
    assert_overflows(
        "native-string",
        "type P { var x; func __string(self) { return strings:from(self); } }\nfunc run() { io:println(P:{x = 1}); }",
    );
}

#[test]
fn methods_that_take_a_function() {
    for call in ["transform(f)", "all(f)", "sort_by(f)", "reduce(0, f)"] {
        assert_overflows(
            "native-callback",
            &format!("func f(x) {{ return [1, 2].{call}; }}\nfunc run() {{ return f(1); }}"),
        );
    }
}

/// All the kinds of calls share one limit.
#[test]
fn a_mix_of_all_of_them() {
    assert_overflows(
        "native-mix",
        r#"
type P {
    var x;
    func __new(x) { return P:{x = [x].transform(func(y) { return P:{x = y} != P:{x = y}; })}; }
    func __equal(self, other) { return strings:from([self]) == ""; }
    func __string(self) { return strings:from({"a" = P(self.x)}); }
}
func run() { return P(1); }
"#,
    );
}

/// Each level adds many calls to the error, which must stay small enough to
/// be copied and shown.
#[test]
fn many_fire_calls_between_the_native_ones() {
    assert_overflows(
        "native-positions",
        "func f(n) {\n    if n > 0 { return f(n - 1); }\n    return [1].transform(func(x) { return f(80); });\n}\nfunc run() { return f(1); }",
    );
}

/// Threads that join one another, each adding its 50 calls to the error.
fn chain_of_joins(end: &str) -> String {
    format!(
        "import(\"io\") as io;\nimport(\"threads\") as threads;\nfunc f(n, calls) {{\n    if n == 0 {{ throw(\"end\"); }}\n    if calls > 0 {{ return f(n, calls - 1); }}\n    return threads:spawn(f, n - 1, 50).join();\n}}\nfunc main() {{ {end} }}\n"
    )
}

#[test]
fn an_error_through_a_long_chain_of_joins() {
    let error = run_err("native-joins", &chain_of_joins("f(110, 50);"));
    assert!(error.starts_with("error: end\n"), "{error}");
}

#[test]
fn a_try_around_a_long_chain_of_joins() {
    assert_eq!(
        run_ok(
            "native-joins-try",
            &chain_of_joins("io:println(try f(110, 50) else 1);"),
        ),
        "1\n"
    );
}

#[test]
fn a_hundred_levels_are_printed() {
    let source = |levels: usize, text: &str| {
        format!(
            "{IMPORTS}func main() {{\n    var v = 7;\n    for (var i = 0; i < {levels}; i += 1) {{ v = [v]; }}\n    {text}\n}}\n"
        )
    };
    let nested = |inside: &str| format!("{}{inside}{}\n", "[".repeat(100), "]".repeat(100));

    assert_eq!(
        run_ok("native-print-100", &source(100, "io:println(v);")),
        nested("7")
    );
    assert_eq!(
        run_ok("native-print-101", &source(101, "io:println(v);")),
        nested("...")
    );
    assert_eq!(
        run_ok(
            "native-print-deep",
            &source(100_000, "io:println(try strings:from(v) else \"failed\");"),
        ),
        nested("...")
    );
}

#[test]
fn every_container_counts_as_a_level() {
    let out = run_ok(
        "native-print-kinds",
        &format!(
            "{IMPORTS}type T {{ var a; }}\nfunc main() {{\n    var v = 7;\n    for (var i = 0; i < 40; i += 1) {{ v = [T:{{a = {{1 = v}}}}, i]; }}\n    io:println(v, [1, [2]]);\n}}\n"
        ),
    );

    // 33 rounds of three levels, then one more vector.
    assert_eq!(out.matches("object {a = {1 = ").count(), 33, "{out}");
    assert_eq!(out.matches("...").count(), 1, "{out}");
    assert!(out.contains("{1 = [..., 6]}"), "{out}");
    // The others are whole, and so is the next value.
    assert!(out.ends_with(", 38]}}, 39] [1, [2]]\n"), "{out}");
}

/// Each `__string` prints a deep value with more of them inside: the levels
/// of all of them add up to thousands.
#[test]
fn deep_values_inside_string_methods() {
    let source = |objects: usize, end: &str| {
        format!(
            "{IMPORTS}type P {{ var x; func __string(self) {{ return strings:from([self.x]); }} }}\nfunc deep(v) {{ for (var i = 0; i < 90; i += 1) {{ v = [v]; }} return v; }}\nfunc text(v) {{ return strings:from(v).len(); }}\nfunc main() {{\n    var v = \"end\";\n    for (var i = 0; i < {objects}; i += 1) {{ v = P:{{x = deep(v)}}; }}\n    {end}\n}}\n"
        )
    };

    // 91 levels for each object, all printed, around `"end"`: an object's
    // text is not quoted.
    assert_eq!(
        run_ok("native-strings", &source(95, "io:println(text(v));")),
        format!("{}\n", 95 * 91 * 2 + 5)
    );
    assert_eq!(
        run_ok(
            "native-strings-try",
            &source(150, "io:println(try text(v) else \"caught\");"),
        ),
        "caught\n"
    );

    let error = run_err("native-strings-error", &source(150, "io:println(v);"));
    assert!(error.starts_with(OVERFLOW), "{error}");
}
