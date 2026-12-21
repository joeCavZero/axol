mod common;

use common::*;

const POINT: &str = r#"
type Point {
    var __type = Point;
    var x: int;
    var y: int;

    func __new(x, y) {
        return Point:{x = x, y = y};
    }
}
"#;

/// Runs `body` inside `main` (after `declarations`) and checks that it
/// succeeds with exactly `expected` on stdout.
fn assert_program_prints(name: &str, declarations: &str, body: &str, expected: &str) {
    let source = format!("import(\"io\") as io;\n{declarations}\nfunc main() {{\n{body}\n}}\n");
    let output = run_source(name, &source);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), expected, "source:\n{source}");
}

/// Runs `body` inside `main` and checks that it fails with `expected` in stderr.
fn assert_program_fails(name: &str, declarations: &str, body: &str, expected: &str) {
    let source = format!("import(\"io\") as io;\n{declarations}\nfunc main() {{\n{body}\n}}\n");
    let output = run_source(name, &source);

    assert_failure(&output);
    assert_stderr_contains(&output, expected);
}

#[test]
fn calling_a_type_runs_new() {
    assert_program_prints(
        "ctor-basic",
        POINT,
        "var p = Point(1, 2);\nio:println(p.x + p.y, p is Point);",
        "3 true\n",
    );
}

#[test]
fn new_gets_only_the_call_arguments() {
    assert_program_prints(
        "ctor-args",
        "type Args { var all: vec; func __new(all...) { return Args:{all = all}; } }",
        "io:println(Args(1, \"a\").all, Args().all);",
        "[1, \"a\"] []\n",
    );
}

#[test]
fn literal_construction_still_works() {
    assert_program_prints(
        "ctor-literal",
        &format!("{POINT}\ntype Size {{ var w: int; }}"),
        "io:println(Point:{x = 1, y = 2}.x, Size:{w = 3}.w);",
        "1 3\n",
    );
}

#[test]
fn type_without_new_is_not_callable() {
    assert_program_fails(
        "ctor-missing",
        "type T { var x: int; }",
        "var t = T(1);",
        "type has no constructor: declare 'func __new(...)' or build it with T:{...}",
    );
}

#[test]
fn new_must_be_a_function() {
    assert_program_fails(
        "ctor-not-function",
        "type T { var __new = 1; }",
        "var t = T(1);",
        "'__new' must be a function",
    );
}

#[test]
fn inherited_new_builds_the_parent_type() {
    // `Point3` inherits `Point`'s `__new`, which builds a `Point`.
    assert_program_prints(
        "ctor-inherited",
        &format!("{POINT}\ntype Point3 : Point {{ var __type = Point3; var z = 9; }}"),
        "var p = Point3(1, 2);\nio:println(p.x, p.y, p is Point, p is Point3, p impls Point3);",
        "1 2 true false false\n",
    );
}

#[test]
fn subtype_with_its_own_new_builds_the_subtype() {
    assert_program_prints(
        "ctor-own-new",
        &format!(
            "{POINT}\ntype Point3 : Point {{ var __type = Point3; var z: int; func __new(x, y, z) {{ return Point3:{{x = x, y = y, z = z}}; }} }}"
        ),
        "var p = Point3(1, 2, 3);\nio:println(p.x, p.y, p.z, p is Point3, p impls Point, Point(4, 5) is Point);",
        "1 2 3 true true true\n",
    );
}

#[test]
fn arguments_follow_fire_call_rules() {
    // Like any Fire function call: missing arguments are nil and extra
    // arguments are dropped.
    assert_program_prints(
        "ctor-arity",
        POINT,
        "var a = Point(1);\nvar b = Point(1, 2, 3);\nio:println(a.y, b.x, b.y);",
        "nil 1 2\n",
    );
}

#[test]
fn other_values_are_not_callable() {
    for (index, call) in [
        "var p = Point(1, 2); p(1);",
        "var i = 1; i(1);",
        "var s = \"s\"; s(1);",
        "io(1);",
    ]
    .iter()
    .enumerate()
    {
        assert_program_fails(
            &format!("ctor-not-callable-{index}"),
            POINT,
            call,
            "value is not callable",
        );
    }
}

#[test]
fn try_and_errors_inside_new() {
    assert_program_prints(
        "ctor-try",
        POINT,
        "var p = try Point(1, 2) else nil;\nio:println(p.x);",
        "1\n",
    );
    assert_program_prints(
        "ctor-try-error",
        "type Bad { var x: int; func __new(v) { return Bad:{x = v / 0}; } }",
        "io:println(try Bad(1) else \"caught\");",
        "caught\n",
    );

    let dir = temp_dir("ctor-error");
    let file = write_file(
        &dir,
        "broken.fire",
        "type Bad {\n    var x: int;\n\n    func __new(v) {\n        return Bad:{x = v / 0};\n    }\n}\n\nfunc main() {\n    var b = Bad(1);\n}\n",
    );

    let output = run_file(&file);

    assert_failure(&output);
    assert_stderr_contains(&output, "broken.fire, line 5");
    assert_stderr_contains(&output, "division by zero");
}

#[test]
fn constructors_work_across_modules() {
    let dir = temp_dir("ctor-modules");
    write_file(
        &dir,
        "geo.fire",
        r#"type Point {
    var x: int;
    var y: int;

    func __new(x, y) { return Point:{x = x, y = y}; }
}

func origin() { return Point(0, 0); }
"#,
    );
    let file = write_file(
        &dir,
        "main.fire",
        r#"import("io") as io;
import("./geo.fire") as geo;

func main() {
    var p = geo:Point(1, 2);
    var o = geo:origin();
    io:println(p.x + p.y, o.x);
}
"#,
    );

    let output = run_file(&file);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "3 0\n");
}

#[test]
fn constructors_work_in_script_mode() {
    // A script's top-level names are locals of the script, which functions
    // cannot see: a type declared in a script cannot name itself in `__new`.
    // Types from an imported module (always program mode) can.
    let dir = temp_dir("ctor-script");
    write_file(
        &dir,
        "geo.fire",
        "type Point { var x: int; var y: int; func __new(x, y) { return Point:{x = x, y = y}; } }\n",
    );
    let file = write_file(
        &dir,
        "script.fire",
        "import(\"io\") as io;\nimport(\"./geo.fire\") as geo;\nio:println(geo:Point(4, 5).y);\n",
    );
    let file = file.to_string_lossy().into_owned();

    let output = run_axol(&["run", "--script", &file], &dir);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "5\n");
}

#[test]
fn printing_an_object_hides_new() {
    assert_program_prints(
        "ctor-print",
        "type Point { var x: int; var y: int; func __new(x, y) { return Point:{x = x, y = y}; } }",
        "io:println(Point(1, 2));",
        "object {x = 1, y = 2}\n",
    );
}
