//! `axol test`: runs the tests of a project.

mod common;

use std::path::Path;

use common::*;

const MAIN: (&str, &str) = ("src/main.fire", "func main() {}\n");

/// Runs `axol test` (plus `args`) in `dir`; returns stdout.
fn test_ok(dir: &Path, args: &[&str]) -> String {
    let output = run_test_in(dir, args);

    assert_clean_success(&output);

    stdout(&output)
}

fn test_err(dir: &Path, args: &[&str]) -> String {
    let output = run_test_in(dir, args);

    assert_failure(&output);
    // Results and errors stay together, in order.
    assert_eq!(stderr(&output), "");

    stdout(&output)
}

fn run_test_in(dir: &Path, args: &[&str]) -> std::process::Output {
    let mut all = vec!["test"];
    all.extend_from_slice(args);

    run_axol(&all, dir)
}

#[test]
fn passing_tests() {
    let root = write_project(
        "test-pass",
        &[
            MAIN,
            // In the order of the file, not of the names.
            (
                "tests/b.fire",
                "import(\"io\") as io;\nfunc test_z() { io:println(\"printed\"); }\nfunc helper(x) { throw(x); }\nfunc _test_no() { throw(1); }\nconst test_value = 1;\nfunc test_a() { return false; }\n",
            ),
            ("tests/a/deep/x.fire", "func test_x() {}\n"),
            ("tests/.hidden/x.fire", "nope"),
            ("tests/inner/axol.toml", "nope"),
            ("tests/inner/x.fire", "nope"),
            // Only tests/ has tests.
            ("src/other.fire", "func test_src() { throw(1); }\n"),
        ],
    );

    let expected = "\
ok    tests/a/deep/x.fire::test_x
printed
ok    tests/b.fire::test_z
ok    tests/b.fire::test_a

3 passed, 0 failed
";

    assert_eq!(test_ok(&root, &[]), expected);
    // From any folder of the project.
    assert_eq!(test_ok(&root.join("tests/a"), &[]), expected);
}

#[test]
fn failing_tests() {
    let root = write_project(
        "test-fail",
        &[
            MAIN,
            (
                "tests/geometry.fire",
                "func test_square() {}\nfunc test_rectangle() {\n    throw(\"expected 6\");\n}\nfunc test_type() { return nil + 1; }\nfunc test_last() {}\n",
            ),
        ],
    );

    let output = test_err(&root, &[]);

    assert!(
        output.starts_with(
            "ok    tests/geometry.fire::test_square\nFAIL  tests/geometry.fire::test_rectangle\nerror: expected 6\n --> tests/geometry.fire:3:5\n"
        ),
        "{output}"
    );
    assert!(
        output.contains("\nFAIL  tests/geometry.fire::test_type\nerror: "),
        "{output}"
    );
    assert!(
        output.ends_with("\nok    tests/geometry.fire::test_last\n\n2 passed, 2 failed\n"),
        "{output}"
    );
}

#[test]
fn globals_are_not_shared() {
    let check = "count = count + 1;\n    state:bump();\n    if count != 1 { throw(\"file\"); }\n    if state:get() != 1 { throw(\"module\"); }\n";
    let root = write_project(
        "test-isolated",
        &[
            MAIN,
            (
                "src/state.fire",
                "var _n = 0;\nfunc bump() { _n = _n + 1; }\nfunc get() { return _n; }\n",
            ),
            (
                "tests/a.fire",
                &format!(
                    "import(\"/state\") as state;\nvar count = 0;\nfunc test_a() {{\n    {check}}}\nfunc test_b() {{\n    {check}}}\n"
                ),
            ),
        ],
    );

    assert!(test_ok(&root, &[]).ends_with("2 passed, 0 failed\n"));
}

#[test]
fn a_filter() {
    let root = write_project(
        "test-filter",
        &[
            MAIN,
            (
                "tests/geometry.fire",
                "func test_square() {}\nfunc test_circle() { throw(1); }\n",
            ),
            ("tests/square.fire", "func test_a() {}\n"),
            // Not selected, so not a failure.
            ("tests/unknown.fire", "func test_b() { return missing; }\n"),
        ],
    );

    assert_eq!(
        test_ok(&root, &["square"]),
        "ok    tests/geometry.fire::test_square\nok    tests/square.fire::test_a\n\n2 passed, 0 failed\n"
    );
    assert_eq!(
        test_ok(&root, &["geometry.fire::test_sq"]),
        "ok    tests/geometry.fire::test_square\n\n1 passed, 0 failed\n"
    );
    assert!(test_err(&root, &["circle"]).ends_with("0 passed, 1 failed\n"));
    assert!(test_err(&root, &["test_b"]).contains("unknown value 'missing'"));
    assert_eq!(test_ok(&root, &["nothing"]), "no tests found\n");
}

#[test]
fn a_file_that_does_not_compile_is_one_failure() {
    let root = write_project(
        "test-broken",
        &[
            MAIN,
            (
                "tests/a.fire",
                "func test_a() { return missing; }\nfunc test_b() {}\n",
            ),
            ("tests/b.fire", "func test_c() {\n    var x = 1\n}\n"),
            ("tests/c.fire", "func test_d() {}\n"),
            // No tests, but still broken.
            ("tests/d.fire", "func helper() { return missing; }\n"),
        ],
    );

    let output = test_err(&root, &[]);

    for expected in [
        "FAIL  tests/a.fire\nerror: unknown value 'missing'\n --> tests/a.fire:1:",
        "FAIL  tests/b.fire\nerror: missing ';' after variable declaration\n --> tests/b.fire:2:",
        "ok    tests/c.fire::test_d\n",
        "FAIL  tests/d.fire\n",
        "\n\n1 passed, 3 failed\n",
    ] {
        assert!(output.contains(expected), "{expected}\n{output}");
    }

    // Its tests are not known, so a filter can't leave it out.
    let output = test_err(&root, &["test_d"]);
    assert!(output.contains("FAIL  tests/b.fire\n"), "{output}");
    assert!(output.ends_with("1 passed, 1 failed\n"), "{output}");
}

#[test]
fn an_error_while_loading_fails_each_test() {
    let root = write_project(
        "test-init",
        &[
            MAIN,
            (
                "tests/a.fire",
                "import(\"/nope\") as nope;\nfunc test_a() {}\nfunc test_b() {}\n",
            ),
        ],
    );

    let output = test_err(&root, &[]);
    assert!(output.contains("module not found"), "{output}");
    assert!(output.ends_with("0 passed, 2 failed\n"), "{output}");
}

#[test]
fn tests_that_can_not_run() {
    let root = write_project(
        "test-params",
        &[
            MAIN,
            (
                "tests/a.fire",
                "func test_one(x) {}\nfunc test_twice() { throw(1); }\nfunc test_twice() {}\nfunc helper(x) {}\n",
            ),
        ],
    );

    let output = test_err(&root, &[]);

    for expected in [
        "FAIL  tests/a.fire::test_one\nerror: the test 'test_one' can't have parameters\n --> tests/a.fire:1:6\n",
        "FAIL  tests/a.fire::test_twice\nerror: the test 'test_twice' is declared twice\n --> tests/a.fire:3:6\n",
        "\n1 passed, 2 failed\n",
    ] {
        assert!(output.contains(expected), "{expected}\n{output}");
    }
}

#[test]
fn private_files_can_be_imported() {
    let root = write_project(
        "test-private",
        &[
            MAIN,
            ("src/geometry/mod.fire", ""),
            (
                "src/geometry/square.fire",
                "const _side = 2;\nfunc area(x) { return x * x; }\n",
            ),
            (
                "tests/deep/a.fire",
                "import(\"/geometry/square\") as square;\nfunc test_area() { if square:area(2) != 4 { throw(1); } }\n",
            ),
        ],
    );

    test_ok(&root, &[]);
    assert_clean_success(&run_axol(&["check"], &root));

    write_file(
        &root,
        "tests/deep/a.fire",
        "import(\"/geometry/square\") as square;\nfunc test_a() { return square:_side; }\nfunc test_main() { import(\"/main\"); }\n",
    );

    let output = test_err(&root, &[]);
    assert!(
        output.contains("attribute not found: '_side'"),
        "names are still private: {output}"
    );
    assert!(
        output.contains("the entry file can't be imported"),
        "{output}"
    );

    // Everyone else still can't.
    write_file(
        &root,
        "src/main.fire",
        "import(\"/geometry/square\") as s;\nfunc main() {}\n",
    );

    for command in ["run", "check"] {
        let output = run_axol(&[command], &root);
        assert_failure(&output);
        assert_stderr_contains(&output, "square.fire is private to its folder");
    }
}

#[test]
fn a_library_and_a_project_that_uses_it() {
    let dir = temp_dir("test-library");
    write_file(&dir, "lib/axol.toml", "name = \"lib\"\nversion = \"1\"\n");
    write_file(&dir, "lib/src/mod.fire", "func two() { return 2; }\n");
    write_file(&dir, "lib/src/private.fire", "const x = 1;\n");
    write_file(
        &dir,
        "lib/tests/a.fire",
        "import(\"/\") as lib;\nimport(\"/private\") as private;\nfunc test_lib() { if lib:two() + private:x != 3 { throw(1); } }\n",
    );
    write_file(
        &dir,
        "app/axol.toml",
        "name = \"app\"\nversion = \"1\"\n[dependencies]\nlib = { path = \"../lib\" }\n",
    );
    write_file(&dir, "app/src/main.fire", "func main() {}\n");
    write_file(
        &dir,
        "app/tests/b.fire",
        "import(\"@lib\") as lib;\nfunc test_app() { if lib:two() != 2 { throw(1); } }\n",
    );

    assert_eq!(
        test_ok(&dir.join("lib"), &[]),
        "ok    tests/a.fire::test_lib\n\n1 passed, 0 failed\n"
    );
    assert_eq!(
        test_ok(&dir.join("app"), &[]),
        "ok    tests/b.fire::test_app\n\n1 passed, 0 failed\n"
    );
}

#[test]
fn process_exit_is_an_error() {
    let root = write_project(
        "test-exit",
        &[
            (
                "src/main.fire",
                "import(\"process\") as process;\nfunc main() { process:exit(3); }\n",
            ),
            (
                "src/quit.fire",
                "import(\"process\") as _process;\nfunc quit() { _process:exit(0); }\n",
            ),
            (
                "tests/a.fire",
                "import(\"/quit\") as q;\nfunc test_exit() { q:quit(); }\nfunc test_after() {}\n",
            ),
        ],
    );

    let output = test_err(&root, &[]);
    assert!(
        output.contains(
            "FAIL  tests/a.fire::test_exit\nerror: process:exit() can't be called in a test\n"
        ),
        "{output}"
    );
    assert!(
        output.ends_with("ok    tests/a.fire::test_after\n\n1 passed, 1 failed\n"),
        "{output}"
    );

    // Only in tests.
    assert_eq!(run_project_in(&root, &[]).status.code(), Some(3));
}

#[test]
fn exactly_one_test() {
    let root = write_project(
        "test-exact",
        &[
            MAIN,
            (
                "tests/a.fire",
                "func test_x() {}\nfunc test_x_too() { throw(1); }\n",
            ),
            // What `axol test tests/a.fire::test_x` would run too.
            ("tests/tests/a.fire", "func test_x() { throw(1); }\n"),
            ("tests/a b;$(c).fire", "func test_x() {}\n"),
            ("tests/broken.fire", "nope"),
        ],
    );

    let one = |name: &str| test_ok(&root, &["--exact", name]);

    assert_eq!(
        one("tests/a.fire::test_x"),
        "ok    tests/a.fire::test_x\n\n1 passed, 0 failed\n"
    );
    assert_eq!(
        one("tests/a b;$(c).fire::test_x"),
        "ok    tests/a b;$(c).fire::test_x\n\n1 passed, 0 failed\n"
    );

    // All those of a file.
    let output = test_err(&root, &["--exact", "tests/a.fire"]);
    assert!(output.starts_with("ok    tests/a.fire::test_x\nFAIL  tests/a.fire::test_x_too\n"));
    assert!(output.ends_with("\n1 passed, 1 failed\n"), "{output}");

    let output = test_err(&root, &["--exact", "tests/broken.fire::test_x"]);
    assert!(output.starts_with("FAIL  tests/broken.fire\n"), "{output}");

    // It was there, or nobody would have asked for it.
    for name in [
        "tests/a.fire::test_",
        "test_x",
        "a.fire::test_x",
        "tests/none.fire",
        "tests/a.fire::",
    ] {
        let output = run_test_in(&root, &["--exact", name]);

        assert_failure(&output);
        assert_stderr_contains(&output, &format!("there is no test '{name}'"));
    }
}

#[test]
fn without_tests() {
    let root = write_project("test-none", &[MAIN]);
    assert_eq!(test_ok(&root, &[]), "no tests found\n");

    write_file(&root, "tests/a.fire", "func helper() {}\n");
    assert_eq!(test_ok(&root, &[]), "no tests found\n");

    let output = run_test_in(&temp_dir("test-no-project"), &[]);
    assert_failure(&output);
    assert_stderr_contains(&output, "no axol.toml found");
}

#[test]
fn run_ignores_the_tests() {
    let root = write_project("test-run", &[MAIN, ("tests/a.fire", "nope")]);

    assert_clean_success(&run_project_in(&root, &[]));
}

#[test]
fn the_examples_pass() {
    for project in ["project", "libraries/vec2"] {
        let output = test_ok(&examples_dir().join(project), &[]);
        assert!(output.contains(" passed, 0 failed\n"), "{output}");
    }
}
