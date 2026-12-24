//! The global `throw(value)`.

mod common;

use common::*;

/// Values `throw` takes, and the message each one gives.
const VALUES: [(&str, &str); 9] = [
    ("\"idade negativa\"", "idade negativa"),
    ("404", "404"),
    ("-1", "-1"),
    ("7u", "7"),
    ("255 as byte", "255"),
    ("0.1f32", "0.1"),
    ("1.5f64", "1.5"),
    ("2.0", "2"),
    ("[\"a\", \"b\"].join(\"-\")", "a-b"),
];

#[test]
fn the_value_is_the_message() {
    for (value, message) in VALUES {
        // As `io:print` writes it, with no import needed for `throw`.
        assert_eq!(
            run_ok(
                "throw-print",
                &program(&["io"], &format!("io:print({value});"))
            ),
            message
        );

        let output = run_source(
            "throw-value",
            &format!("func main() {{\n    throw({value});\n}}\n"),
        );
        let marked = format!("2 |     throw({value});\n  |     ^\n");

        assert_failure(&output);
        assert_eq!(stdout(&output), "");

        let error = stderr(&output);
        assert!(
            error.starts_with(&format!("error: {message}\n")),
            "{value}: {error}"
        );
        assert!(error.contains("throw-value.fire:2:5\n"), "{error}");
        // Nothing after the `^`: the value is not shown twice.
        assert!(error.ends_with(&marked), "{error}");
    }
}

#[test]
fn try_catches_it() {
    for (value, _) in VALUES {
        let body = format!(
            "io:println(try throw({value}));\nio:println(try throw({value}) else 0);\nio:println(\"after\");"
        );

        assert_eq!(
            run_ok("throw-try", &program(&["io"], &body)),
            "nil\n0\nafter\n",
            "{value}"
        );
    }
}

#[test]
fn other_arguments_are_errors() {
    let expected = "throw() expected a string or a number as argument 1, got";

    let cases = [
        ("nil", format!("{expected} nil")),
        ("[1]", format!("{expected} vec")),
        ("true", format!("{expected} bool")),
        ("{\"a\" = 1}", format!("{expected} map")),
        ("main", format!("{expected} function")),
        ("", "throw() expected 1 argument, got 0".to_string()),
        (
            "\"a\", \"b\"",
            "throw() expected 1 argument, got 2".to_string(),
        ),
    ];

    for (arguments, expected) in cases {
        let error = run_err(
            "throw-arguments",
            &format!("func main() {{ throw({arguments}); }}\n"),
        );

        assert!(
            error.starts_with(&format!("error: {expected}\n")),
            "{arguments}: {error}"
        );
    }
}

/// Declarations that throw when `main` runs `call`, which is where the error
/// must be found: `throw-<name>.fire:2:`.
fn assert_goes_through(name: &str, declarations: &str, call: &str) {
    let source = |body: &str| {
        format!(
            "import(\"io\") as io;\n{declarations}\nimport(\"threads\") as threads;\nfunc main() {{\n{body}\n}}\n"
        )
    };
    let file = format!("throw-{name}");

    let output = run_ok(
        &file,
        &source(&format!("io:println(try {call} else \"caught\");")),
    );
    assert_eq!(output, "caught\n", "{name}");

    let error = run_err(&file, &source(&format!("{call};")));
    assert!(error.starts_with("error: boom\n"), "{name}: {error}");
    assert!(
        error.contains(&format!("{file}.fire:2:")),
        "{name}: {error}"
    );
}

#[test]
fn goes_through_every_kind_of_call() {
    assert_goes_through(
        "nested",
        "func inner() { throw(\"boom\"); } func outer() { inner(); return 1; }",
        "outer()",
    );
    assert_goes_through(
        "new",
        "type P { var x: int; func __new(x) { throw(\"boom\"); } }",
        "P(1)",
    );
    assert_goes_through(
        "string",
        "type P { var x: int; func __string(self) { throw(\"boom\"); } }",
        "io:println(P:{x = 1})",
    );
    assert_goes_through(
        "transform",
        "func f(x) { if x == 2 { throw(\"boom\"); } return x; }",
        "[1, 2, 3].transform(f)",
    );
}

#[test]
fn a_thread_gives_its_error_in_get() {
    let source = |end: &str| {
        program(
            &["io", "threads"],
            &format!(
                "var t = threads:spawn(work);\nwhile !t.is_finished() {{ threads:yield(); }}\nio:println(t.state());\n{end}"
            ),
        ) + "func work() { throw(\"boom\"); }\n"
    };

    assert_eq!(
        run_ok(
            "throw-thread",
            &source("io:println(try t.get() else \"caught\");")
        ),
        "failed\ncaught\n"
    );

    let output = run_source("throw-thread", &source("t.get();"));

    assert_failure(&output);
    assert_eq!(stdout(&output), "failed\n");
    assert!(
        stderr(&output).starts_with("error: boom\n"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn works_in_an_imported_module() {
    let lib = (
        "src/lib/mod.fire",
        "func check(n) {\n    if n < 0 { throw(\"negative: \" .. (n as string)); }\n    return n;\n}\n",
    );
    let main = |body: &str| {
        format!("import(\"io\") as io;\nimport(\"/lib\") as lib;\nfunc main() {{ {body} }}\n")
    };

    let out = project_ok(
        "throw-module",
        &[
            (
                "src/main.fire",
                &main("io:println(lib:check(1), try lib:check(-1) else \"caught\");"),
            ),
            lib,
        ],
    );
    assert_eq!(out, "1 caught\n");

    let error = project_err(
        "throw-module",
        &[("src/main.fire", &main("lib:check(-1);")), lib],
    );
    assert!(
        error.starts_with("error: negative: -1\n --> src/lib/mod.fire:2:16\n"),
        "{error}"
    );

    // While the module is being loaded.
    let error = project_err(
        "throw-module-init",
        &[
            ("src/main.fire", &main("")),
            (
                "src/lib/mod.fire",
                "func load() { throw(\"boom\"); }\nvar x = load();\n",
            ),
        ],
    );
    assert!(error.starts_with("error: boom\n"), "{error}");
}

#[test]
fn the_example_prints_what_it_says() {
    let output = run_file(&examples_dir().join("throw.fire"));

    assert_clean_success(&output);
    assert_eq!(
        stdout(&output),
        "30\nnil\n0\nage 30\nunknown age\nbalance: 0\nnot found\n"
    );
}
