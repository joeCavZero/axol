//! `axol check`: finds errors without running anything.

mod common;

use std::fs;
use std::path::Path;

use common::*;

const MAIN: &str = "func main() {}\n";

fn check_ok(dir: &Path) -> String {
    let output = run_axol(&["check"], dir);

    assert_clean_success(&output);

    stdout(&output)
}

/// Checks a project that has errors; returns stderr.
fn check_err(name: &str, files: &[(&str, &str)]) -> String {
    let root = write_project(name, files);
    let output = run_axol(&["check"], &root);

    assert_failure(&output);
    assert_eq!(stdout(&output), "");

    stderr(&output)
}

#[test]
fn a_correct_project() {
    let root = write_project(
        "check-ok",
        &[
            (
                "src/main.fire",
                "import(\"io\") as io;\nimport(\"/geometry\") as geometry;\nimport(\"/side\") as side;\nfunc main() { io:println(geometry:area(2)); }\n",
            ),
            ("src/side.fire", "const x = 1;\n"),
            (
                "src/geometry/mod.fire",
                "import(\"/geometry/square\") as _s;\n_s:area as area;\n",
            ),
            (
                "src/geometry/square.fire",
                "func area(x) { return x * x; }\n",
            ),
            (
                "tests/deep/a.fire",
                "import(\"/geometry\") as g;\nfunc test() { return g:area(1); }\n",
            ),
            // Not part of the project.
            ("other.fire", "nope"),
            ("src/.hidden/a.fire", "nope"),
            ("src/inner/axol.toml", "nope"),
            ("src/inner/src/a.fire", "nope"),
            ("src/notes.txt", "nope"),
        ],
    );

    assert_eq!(check_ok(&root), "checked 5 files\n");
    // From a folder inside the project, too.
    assert_eq!(check_ok(&root.join("src/geometry")), "checked 5 files\n");
}

#[test]
fn errors_of_all_files_come_together() {
    let error = check_err(
        "check-errors",
        &[
            // Nobody imports these two.
            ("src/z.fire", "const x = 1;\nfunc f() { x = 2; }\n"),
            ("src/b/a.fire", "func f() { return missing; }\n"),
            ("src/main.fire", "func main() {\n    var x = 1\n}\n"),
            ("src/good.fire", "const y = 1;\n"),
            ("tests/t.fire", "import(\"nope\") as n;\n"),
        ],
    );

    // Each one in today's format, in order of path, with one count.
    let positions: Vec<&str> = error
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("--> "))
        .collect();

    assert_eq!(
        positions,
        [
            "src/b/a.fire:1:19",
            "src/main.fire:2:13",
            "src/z.fire:2:12",
            "tests/t.fire:1:1",
        ],
        "{error}"
    );
    assert!(error.contains("error: unknown value 'missing'"), "{error}");
    assert!(error.contains("error: missing ';'"), "{error}");
    assert!(error.contains("error: cannot assign to"), "{error}");
    assert!(error.ends_with("\n\n4 errors\n"), "{error}");
    assert_eq!(error.matches(" errors").count(), 1, "{error}");
}

#[test]
fn imports_are_resolved() {
    let error = check_err(
        "check-imports",
        &[
            (
                "src/main.fire",
                "import(\"/missing\") as a;\nimport(\"nope\") as b;\nimport(\"@lib\") as c;\nfunc main() {\n    return import(\"/shapes/circle\");\n}\n",
            ),
            ("src/shapes/circle.fire", "import(\"./x\") as x;\n"),
        ],
    );

    for expected in [
        "error: import(\"/missing\") failed: module not found: no missing.fire or missing/mod.fire in",
        "error: module 'nope' not found\n --> src/main.fire:2:1\n  |\n2 | import(\"nope\") as b;\n  | ^\n",
        "error: import(\"@lib\") failed: library 'lib' is not in the [dependencies] of",
        "error: import(\"/shapes/circle\") failed: circle.fire is private to its folder",
        " --> src/main.fire:5:12\n",
        "error: import(\"./x\") failed: './' is not allowed in import paths",
        "5 errors",
    ] {
        assert!(error.contains(expected), "{expected}\n{error}");
    }
}

/// The message and the position are the ones of `axol run`.
#[test]
fn an_import_fails_as_when_it_runs() {
    let root = write_project(
        "check-same",
        &[(
            "src/main.fire",
            "import(\"io\") as io;\n  import(\"/x\") as x;\nfunc main() {}\n",
        )],
    );

    assert_eq!(
        stderr(&run_axol(&["check"], &root)),
        stderr(&run_axol(&["run"], &root))
    );
}

#[test]
fn imports_that_can_not_be_known_are_ignored() {
    let root = write_project(
        "check-computed",
        &[(
            "src/main.fire",
            "var name = \"x\";\nfunc main() {\n    try import(\"/\" .. name);\n    try import(name);\n    var extra = try import(\"@extra\") else nil;\n}\n",
        )],
    );

    assert_eq!(check_ok(&root), "checked 1 file\n");
    assert_clean_success(&run_project_in(&root, &[]));
}

#[test]
fn a_project_and_its_library() {
    let dir = temp_dir("check-library");
    write_file(
        &dir,
        "app/axol.toml",
        "name = \"app\"\nversion = \"1\"\n[dependencies]\nlib = { path = \"../lib\" }\ngit = { git = \"github:a/b\", branch = \"main\" }\n",
    );
    write_file(
        &dir,
        "app/src/main.fire",
        "import(\"@lib\") as lib;\nfunc main() {}\n",
    );
    write_file(&dir, "lib/axol.toml", "name = \"lib\"\nversion = \"1\"\n");
    write_file(&dir, "lib/src/mod.fire", "const x = 1;\n");
    write_file(&dir, "lib/src/broken.fire", "nope");

    // The library's own errors are only its own.
    assert_eq!(check_ok(&dir.join("app")), "checked 1 file\n");

    let output = run_axol(&["check"], &dir.join("lib"));
    assert_failure(&output);
    assert_stderr_contains(&output, "src/broken.fire:1");

    // Without a main.fire.
    fs::remove_file(dir.join("lib/src/broken.fire")).unwrap();
    assert_eq!(check_ok(&dir.join("lib")), "checked 1 file\n");

    write_file(
        &dir,
        "app/src/main.fire",
        "import(\"@git\") as g;\nfunc main() {}\n",
    );
    let output = run_axol(&["check"], &dir.join("app"));
    assert_failure(&output);
    assert_stderr_contains(
        &output,
        "library 'git' is not installed: run 'axol install'",
    );
    assert!(!dir.join("app/.axol").exists());
}

#[test]
fn the_entry_needs_a_main() {
    let error = check_err(
        "check-no-main",
        &[("src/main.fire", "const x = 1;\n"), ("src/a.fire", "nope")],
    );
    assert!(
        error.contains("error: 'src/main.fire' must declare func main"),
        "{error}"
    );
    assert!(error.contains("src/a.fire:1"), "{error}");

    let error = check_err("check-no-entry", &[("src/a.fire", "const x = 1;\n")]);
    assert!(error.contains("entry file not found"), "{error}");

    // Not even the folder.
    let error = check_err("check-empty", &[]);
    assert!(error.contains("entry file not found"), "{error}");
}

#[test]
fn a_single_file() {
    let dir = temp_dir("check-file");
    write_file(&dir, "good.fire", &format!("import(\"io\") as io;\n{MAIN}"));
    write_file(&dir, "local.fire", &format!("import(\"/x\") as x;\n{MAIN}"));
    write_file(&dir, "no_main.fire", "const x = 1;\n");

    let output = run_axol(&["check", "good.fire"], &dir);
    assert_clean_success(&output);
    assert_eq!(stdout(&output), "checked 1 file\n");

    for (file, expected) in [
        ("local.fire", "local imports need a project"),
        ("no_main.fire", "'no_main.fire' must declare func main"),
        ("nope.fire", "failed to open 'nope.fire'"),
        (
            "good",
            "'good' is not a .fire file: to check a project, use 'axol check' inside it",
        ),
    ] {
        let output = run_axol(&["check", file], &dir);
        assert_failure(&output);
        assert_stderr_contains(&output, expected);
    }
}

#[test]
fn nothing_runs() {
    let init = |name: &str| {
        format!(
            "import(\"fs\") as _fs;\nvar _x = _fs:write(\"{name}\", \"ran\");\nfunc main() {{ _fs:write(\"{name}\", \"ran\"); }}\n"
        )
    };
    let root = write_project(
        "check-nothing-runs",
        &[
            (
                "src/main.fire",
                &format!("import(\"/lib\") as lib;\n{}", init("main.txt")),
            ),
            ("src/lib/mod.fire", &init("lib.txt")),
        ],
    );

    assert_eq!(check_ok(&root), "checked 2 files\n");
    assert!(!root.join("main.txt").exists());
    assert!(!root.join("lib.txt").exists());

    // It would, if anything ran.
    assert_clean_success(&run_project_in(&root, &[]));
    assert!(root.join("main.txt").exists());
    assert!(root.join("lib.txt").exists());
}

#[cfg(unix)]
#[test]
fn links_do_not_repeat_files() {
    use std::os::unix::fs::symlink;

    let root = write_project(
        "check-links",
        &[
            ("src/main.fire", MAIN),
            ("src/a/mod.fire", ""),
            ("shared/mod.fire", ""),
        ],
    );
    let outside = write_file(&temp_dir("check-outside"), "x.fire", "nope");

    symlink("..", root.join("src/a/up")).unwrap();
    symlink("a", root.join("src/again")).unwrap();
    symlink("main.fire", root.join("src/alias.fire")).unwrap();
    symlink("nothing", root.join("src/broken.fire")).unwrap();
    symlink(outside, root.join("src/outside.fire")).unwrap();
    // Importable as "/shared", so it is checked.
    symlink("../shared", root.join("src/shared")).unwrap();

    assert_eq!(check_ok(&root), "checked 3 files\n");
}

#[test]
fn the_examples_are_correct() {
    for project in ["project", "libraries/game", "libraries/vec2"] {
        check_ok(&examples_dir().join(project));
    }

    let output = run_axol(&["check", "throw.fire"], &examples_dir());
    assert_clean_success(&output);
}
