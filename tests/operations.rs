mod common;

use common::*;

/// Runs `body` inside `main` (after the given declarations) and checks that
/// it succeeds with exactly `expected` on stdout.
fn assert_program_prints(name: &str, declarations: &str, body: &str, expected: &str) {
    let source = format!("import(\"io\") as io;\n{declarations}\nfunc main() {{\n{body}\n}}\n");
    let output = run_source(name, &source);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), expected, "source:\n{source}");
}

const PEOPLE: &str = r#"
type Person {
    var __type = Person;
    var name: string;
    var age: int;

    func greet(self) { return "hi " .. self.name; }
}

type User {
    var name: string;
    var age: int;
}

type Named {
    var name: string;
}

type Pet {
    var name: string;
    var owner: string;
    var legs: int;
}
"#;

#[test]
fn primitives_match_exactly() {
    assert_program_prints(
        "ops-primitives",
        "",
        r#"io:println(1 is int, 1 is uint, 1u is int, "s" is int, nil is type nil, "s" is string);
io:println(1.5 is f32, 1.5 is f64, 2b is byte, false is bool, nil is int);"#,
        "true false false false true true\ntrue false true true false\n",
    );
}

#[test]
fn any_is_false_for_is_and_true_for_impls() {
    assert_program_prints(
        "ops-any",
        "",
        "io:println(1 is any, 1 impls any, nil impls any);",
        "false true true\n",
    );
}

#[test]
fn vec_and_map_only_check_the_kind() {
    assert_program_prints(
        "ops-containers",
        "",
        r#"var t = vec;
io:println([1] is vec, {} is map, [] impls vec, {"a" = [1]} impls map);
io:println({} is vec, [1] is map, "s" is vec);
io:println([1] is t, {} is t);"#,
        "true true true true\nfalse false false\ntrue false\n",
    );
}

#[test]
fn types_functions_and_modules() {
    let dir = temp_dir("ops-kinds");
    write_file(&dir, "m.fire", "var x = 1;\n");
    let file = write_file(
        &dir,
        "main.fire",
        r#"import("io") as io;
import("./m.fire") as m;

func f() {}
oper plus(a, b) { return a + b; }

func main() {
    io:println(int is type type, f is func, m is mod, io is mod);
    io:println(plus is oper, plus is func, f is type type, 1 is mod);
}
"#,
    );

    let output = run_file(&file);

    assert_clean_success(&output);
    assert_eq!(
        stdout(&output),
        "true true true true\ntrue false false false\n"
    );
}

#[test]
fn custom_types_is_nominal_and_impls_structural() {
    assert_program_prints(
        "ops-custom",
        PEOPLE,
        r#"var p = Person:{name = "Joe", age = 21};
var u = User:{name = "Mary", age = 30};
var n = Named:{name = "Ann"};
io:println(p is Person, p is User, u is User, u impls User);
io:println(p impls User, n impls User, n impls Named, u impls Pet);
io:println(1 is Person, 1 impls User, "s" impls Named, [1] impls User);"#,
        "true false false true\ntrue false true false\nfalse false false false\n",
    );
}

#[test]
fn type_field_that_is_not_a_custom_type_is_false() {
    assert_program_prints(
        "ops-bad-type-field",
        "type A { var __type = int; var x: int; }\ntype B { var __type = 1; }",
        "io:println(A:{x = 1} is A, B:{} is B);",
        "false false\n",
    );
}

#[test]
fn impls_with_a_vec_of_types() {
    assert_program_prints(
        "ops-impls-vec",
        "const number = [int, uint, f32, f64];",
        r#"io:println(1 impls [string, int], "a" impls [int, uint], 1.5 impls number, [] impls []);"#,
        "true false true false\n",
    );
}

#[test]
fn is_requires_a_type() {
    let output = run_source(
        "ops-is-error",
        "import(\"io\") as io;\nfunc main() { io:println(1 is 2); }\n",
    );

    assert_failure(&output);
    assert_stderr_contains(&output, "is expected a type on the right side");
}

#[test]
fn impls_requires_types() {
    let output = run_source(
        "ops-impls-vec-error",
        "import(\"io\") as io;\nfunc main() { io:println(1 impls [int, 2]); }\n",
    );

    assert_failure(&output);
    assert_stderr_contains(&output, "impls expected a vec containing only types");

    let output = run_source(
        "ops-impls-error",
        "import(\"io\") as io;\nfunc main() { io:println(1 impls \"int\"); }\n",
    );

    assert_failure(&output);
    assert_stderr_contains(
        &output,
        "impls expected a type or a vec of types on the right side",
    );
}

#[test]
fn operations_work_inside_imported_modules() {
    let dir = temp_dir("ops-imported");
    write_file(
        &dir,
        "m.fire",
        "type T { var __type = T; }\nfunc check(v) { return [v is int, v impls [string], T:{} is T]; }\n",
    );
    let file = write_file(
        &dir,
        "main.fire",
        "import(\"io\") as io;\nimport(\"./m.fire\") as m;\nfunc main() { io:println(m:check(1), m:check(\"a\")); }\n",
    );

    let output = run_file(&file);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "[true, false, true] [false, true, true]\n");
}

#[test]
fn operations_work_in_script_mode() {
    let output = run_script_source(
        "ops-script",
        "import(\"io\") as io;\nio:println(1 is int);\n",
    );

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "true\n");
}
