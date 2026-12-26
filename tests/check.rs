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
                "import(\"io\") as io;\nimport(\"/geometry\") as geometry;\nimport(\"/side\") as side;\nfunc main() { io:println(geometry:area(side:x)); }\n",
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
            "import(\"io\") as io;\n  import(\"/x\") as x;\nfunc main() { io:println(x); }\n",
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
            "var name = \"x\";\nfunc main() {\n    try import(\"/\" .. name);\n    try import(name);\n    var extra = try import(\"@extra\") else nil;\n    return extra;\n}\n",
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
        "import(\"@lib\") as lib;\nfunc main() { return lib:x; }\n",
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
    write_file(
        &dir,
        "good.fire",
        "import(\"io\") as io;\nfunc main() { io:println(1); }\n",
    );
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
                &format!(
                    "import(\"/lib\"):done as _done;\nvar done = _done;\n{}",
                    init("main.txt")
                ),
            ),
            (
                "src/lib/mod.fire",
                &format!("const done = 1;\n{}", init("lib.txt")),
            ),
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

    // Without warnings too: a correct program has none.
    for file in fs::read_dir(examples_dir()).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();

        if name.ends_with(".fire") {
            assert_clean_success(&run_axol(&["check", &name], &examples_dir()));
        }
    }
}

/// Runs `axol check`, which must find no errors; returns its warnings.
fn check_warnings(files: &[(&str, &str)]) -> Vec<String> {
    let output = run_axol(&["check"], &write_project("check-warnings", files));

    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).starts_with("checked "));

    warnings_of(&stderr(&output))
}

/// Each one as `path:line:column message`.
fn warnings_of(shown: &str) -> Vec<String> {
    let lines: Vec<&str> = shown.lines().collect();

    lines
        .windows(2)
        .filter_map(|pair| {
            let message = pair[0].strip_prefix("warning: ")?;
            let (_, place) = pair[1].split_once("--> ")?;

            Some(format!("{place} {message}"))
        })
        .collect()
}

#[test]
fn warnings_do_not_fail() {
    let root = write_project(
        "check-warns",
        &[
            (
                "src/main.fire",
                "import(\"io\") as io;\nimport(\"math\") as math;\nfunc main() {\n    io:prinln(1);\n}\n",
            ),
            ("tests/a.fire", "func test_a() { var x = 1; }\n"),
        ],
    );

    let output = run_axol(&["check"], &root);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout(&output), "checked 2 files\n");
    assert_eq!(
        stderr(&output),
        "\
warning: 'math' is imported but never used
 --> src/main.fire:2:1
  |
2 | import(\"math\") as math;
  | ^

warning: 'io' has no 'prinln'; did you mean 'println'?
 --> src/main.fire:4:8
  |
4 |     io:prinln(1);
  |        ^

warning: 'x' is never used
 --> tests/a.fire:1:21
  |
1 | func test_a() { var x = 1; }
  |                     ^

3 warnings
"
    );

    // With an error, both are there, and it fails.
    write_file(&root, "src/b.fire", "const x = nope;\n");
    write_file(&root, "src/c.fire", "func f() { var x = 1 }\n");

    let output = run_axol(&["check"], &root);
    assert_failure(&output);
    assert_eq!(stdout(&output), "");

    let error = stderr(&output);
    assert!(error.contains("error: unknown value 'nope'"), "{error}");
    assert!(error.contains("\n\n2 errors\n\nwarning: "), "{error}");
    assert!(error.ends_with("\n\n3 warnings\n"), "{error}");

    // A single file too.
    let output = run_axol(&["check", "src/../tests/a.fire"], &root);
    assert_failure(&output);
    assert_eq!(warnings_of(&stderr(&output)).len(), 1);
}

#[test]
fn members_that_do_not_exist() {
    let main = "\
import(\"io\") as io;
import(\"/geo\") as geo;
import(\"/broken\") as broken;
const other = io;
mod local { var x = 1; }
mod open { var x = 1; }
var changed = io;
func f(m: geo:Nope) { changed = m; }
func main() {
    io:nope;
    other:prin;
    import(\"math\"):pii;
    geo:_hidden;
    geo:_nope;
    geo:inner:xx;
    geo:Shap;
    local:y;

    // Nothing is known, or it may be there.
    geo.nope;
    broken:nope;
    changed:nope;
    open:added = 1;
    open:added;
    io:mine = 1;
    io:mine;
    f:nope;
    try io:nope() else 1;
    try (io:nope)() else 1;
    geo:make().nope;
    geo:make().inside:nope;

    // They are.
    geo:area;
    geo:inner:x;
    local:x;
    open:x;
}
";

    let root = write_project(
        "check-members",
        &[
            ("src/main.fire", main),
            ("src/broken.fire", "const a = 1\n"),
            (
                "src/geo/mod.fire",
                "const _hidden = 1;\nconst area = 2;\nmod inner { var x = 1; }\ntype Shape {}\nfunc make() -> Shape { return Shape:{}; }\n",
            ),
        ],
    );

    assert_eq!(
        warnings_of(&stderr(&run_axol(&["check"], &root))),
        [
            "src/main.fire:8:15 'geo' has no 'Nope'",
            "src/main.fire:10:8 'io' has no 'nope'",
            "src/main.fire:11:11 'other' has no 'prin'; did you mean 'print'?",
            "src/main.fire:12:20 'math' has no 'pii'; did you mean 'pi'?",
            "src/main.fire:13:9 '_hidden' is private to its file",
            "src/main.fire:14:9 'geo' has no '_nope'",
            "src/main.fire:15:15 'geo:inner' has no 'xx'; did you mean 'x'?",
            "src/main.fire:16:9 'geo' has no 'Shap'; did you mean 'Shape'?",
            "src/main.fire:17:11 'local' has no 'y'",
        ]
    );
}

#[test]
fn names_that_nothing_uses() {
    let found = check_warnings(&[
        // Nobody can import the entry.
        (
            "src/main.fire",
            "import(\"io\") as io;\nconst time = import(\"time\");\nimport(\"math\"):pi as pi;\nconst x = 1;\nfunc main() { return pi; }\n",
        ),
        // An import is exported, unless it is private.
        (
            "src/lib.fire",
            "import(\"io\") as io;\nimport(\"math\") as _math;\nimport(\"time\") as _time;\nconst now = _time:now_ms;\nconst _x = 1;\n",
        ),
        (
            "src/locals.fire",
            "\
func f(a, b) {
    var used = 1;
    var unused = used;
    const c, _d = 1, 2;
    f(1, 2) as e;
    func g() {}
    import(\"io\") as io;
    import(\"fs\") as _fs;
    for each i, v in [1] {}
    for (var n = 0; n < 1; n++) {}
    { var used = 2; }
    var written;
    written = 1;
    const x = 1;
    return [used:{x = 1}, a.x, func(x) { return 1; }];
}
type T { func m(self) { const t = 1; } }
",
        ),
        (
            "tests/a.fire",
            "import(\"io\") as io;\nimport(\"math\") as math;\nfunc test_a() { return math:pi; }\n",
        ),
    ]);

    assert_eq!(
        found,
        [
            "src/lib.fire:2:1 '_math' is imported but never used",
            "src/locals.fire:3:9 'unused' is never used",
            "src/locals.fire:4:11 'c' is never used",
            "src/locals.fire:5:16 'e' is never used",
            "src/locals.fire:6:10 'g' is never used",
            "src/locals.fire:7:5 'io' is imported but never used",
            "src/locals.fire:11:11 'used' is never used",
            "src/locals.fire:14:11 'x' is never used",
            "src/locals.fire:17:31 't' is never used",
            "src/main.fire:1:1 'io' is imported but never used",
            "src/main.fire:2:1 'time' is imported but never used",
            "tests/a.fire:1:1 'io' is imported but never used",
        ]
    );
}

/// When `tests/` is where imports start too, a test can import another.
#[test]
fn a_test_that_can_be_imported() {
    let root = write_project(
        "check-tests-in-root",
        &[
            ("main.fire", MAIN),
            ("tests/a.fire", "import(\"io\") as io;\n"),
            (
                "tests/b.fire",
                "import(\"/tests/a\") as a;\nfunc test_b() { a:io:println(1); }\n",
            ),
        ],
    );

    write_file(
        &root,
        "axol.toml",
        "name = \"a\"\nversion = \"1\"\nentry = \"main.fire\"\n",
    );

    assert_eq!(check_ok(&root), "checked 3 files\n");
}
