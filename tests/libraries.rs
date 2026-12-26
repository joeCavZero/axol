//! Libraries: `[dependencies]` in `axol.toml` and `import("@name")`.

mod common;

use std::path::{Path, PathBuf};

use common::*;

/// Writes `files` in a temporary folder that holds several projects.
fn workspace(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = temp_dir(name);

    for (path, source) in files {
        write_file(&dir, path, source);
    }

    axol::project::canonicalize(dir).unwrap()
}

/// `path`, inside `dir`, as Axol shows it: with the separator of the system.
fn shown(dir: &Path, path: &str) -> String {
    let path = path
        .split('/')
        .fold(dir.to_path_buf(), |dir, part| dir.join(part));

    path.to_string_lossy().into_owned()
}

/// An `axol.toml` with these lines under `[dependencies]`.
fn manifest(dependencies: &str) -> String {
    format!("name = \"x\"\nversion = \"0.1.0\"\n\n[dependencies]\n{dependencies}\n")
}

/// Runs the project `app` of a workspace, which must succeed; returns stdout.
fn app_ok(dir: &Path) -> String {
    let output = run_project_in(&dir.join("app"), &[]);

    assert_clean_success(&output);

    stdout(&output)
}

/// Runs the project `app` of a workspace, which must fail; returns stderr.
fn app_err(dir: &Path) -> String {
    let output = run_project_in(&dir.join("app"), &[]);

    assert_failure(&output);

    stderr(&output)
}

const LIB: &str = "lib = { path = \"../lib\" }";

/// Imports `@lib` and prints `lib:get()`.
const MAIN: &str =
    "import(\"io\") as io;\nimport(\"@lib\") as lib;\nfunc main() { io:println(lib:get()); }\n";

#[test]
fn a_path_library_is_relative_to_its_axol_toml() {
    let dir = workspace(
        "lib-path",
        &[
            ("app/axol.toml", &manifest(LIB)),
            ("app/src/main.fire", MAIN),
            ("app/src/deep/er/x.fire", ""),
            ("lib/axol.toml", &manifest("")),
            ("lib/src/mod.fire", "func get() { return 7; }\n"),
        ],
    );

    for cwd in ["app", "app/src", "app/src/deep/er"] {
        let output = run_project_in(&dir.join(cwd), &[]);

        assert_clean_success(&output);
        assert_eq!(stdout(&output), "7\n", "{cwd}");
    }

    // An absolute path, and a library with another root of imports.
    let absolute = format!(
        "lib = {{ path = \"{}\" }}",
        dir.join("other").to_string_lossy().replace('\\', "\\\\")
    );
    write_file(&dir, "app/axol.toml", &manifest(&absolute));
    write_file(
        &dir,
        "other/axol.toml",
        "name = \"o\"\nversion = \"1\"\nentry = \"code/start.fire\"\n",
    );
    write_file(&dir, "other/code/mod.fire", "func get() { return 8; }\n");

    assert_eq!(app_ok(&dir), "8\n");
}

#[test]
fn each_package_has_its_own_root() {
    let dir = workspace(
        "lib-roots",
        &[
            ("app/axol.toml", &manifest(LIB)),
            (
                "app/src/main.fire",
                "import(\"io\") as io;\nimport(\"/interno\") as interno;\nimport(\"@lib\") as lib;\nfunc main() { io:println(interno:name, lib:get(), lib:late()); }\n",
            ),
            ("app/src/interno.fire", "const name = \"app\";\n"),
            ("lib/axol.toml", &manifest("")),
            (
                "lib/src/mod.fire",
                "import(\"/interno\") as _interno;\nfunc get() { return _interno:name; }\nfunc late() { return import(\"/interno\"):name; }\n",
            ),
            ("lib/src/interno.fire", "const name = \"lib\";\n"),
        ],
    );

    assert_eq!(app_ok(&dir), "app lib lib\n");
}

#[test]
fn a_package_sees_only_its_own_dependencies() {
    let dir = workspace(
        "lib-transitive",
        &[
            ("app/axol.toml", &manifest(LIB)),
            ("app/src/main.fire", MAIN),
            // Relative to lib/, not to app/ or the current folder.
            (
                "lib/axol.toml",
                &manifest("second = { path = \"vendor/second\" }"),
            ),
            (
                "lib/src/mod.fire",
                "import(\"@second\") as _second;\nfunc get() { return _second:x + import(\"@second\"):x; }\n",
            ),
            ("lib/vendor/second/axol.toml", &manifest("")),
            ("lib/vendor/second/src/mod.fire", "const x = 21;\n"),
        ],
    );

    assert_eq!(app_ok(&dir), "42\n");

    // The project does not see the library's dependency...
    write_file(
        &dir,
        "app/src/main.fire",
        "import(\"@lib\") as lib;\nfunc main() { import(\"@second\"); }\n",
    );

    let expected = format!(
        "import(\"@second\") failed: library 'second' is not in the [dependencies] of '{}'",
        shown(&dir, "app/axol.toml")
    );
    let error = app_err(&dir);
    assert!(error.contains(&expected), "{error}");

    // ...nor the library the project's, even after init.
    write_file(
        &dir,
        "app/axol.toml",
        &manifest(&format!("{LIB}\nmine = {{ path = \"../mine\" }}")),
    );
    write_file(&dir, "app/src/main.fire", MAIN);
    write_file(&dir, "mine/axol.toml", &manifest(""));
    write_file(&dir, "mine/src/mod.fire", "");
    write_file(
        &dir,
        "lib/src/mod.fire",
        "func get() { return import(\"@mine\"); }\n",
    );

    let expected = format!(
        "library 'mine' is not in the [dependencies] of '{}'",
        shown(&dir, "lib/axol.toml")
    );
    let error = app_err(&dir);
    assert!(error.contains(&expected), "{error}");
}

#[test]
fn the_same_folder_is_one_library() {
    let dir = workspace(
        "lib-shared",
        &[
            (
                "app/axol.toml",
                &manifest(
                    "a = { path = \"../lib\" }\nb = { path = \"../other/../lib/\" }\nother = { path = \"../other\" }",
                ),
            ),
            (
                "app/src/main.fire",
                "import(\"io\") as io;\nimport(\"@a\") as a;\nimport(\"@b\") as b;\nimport(\"@other\") as other;\nfunc main() { a:bump(); other:bump(); io:println(a:count, b:count); }\n",
            ),
            ("lib/axol.toml", &manifest("")),
            (
                "lib/src/mod.fire",
                "import(\"io\") as _io;\nvar count = 0;\nvar _loaded = load();\nfunc load() { _io:println(\"loaded\"); return true; }\nfunc bump() { count++; }\n",
            ),
            ("other/axol.toml", &manifest(LIB)),
            (
                "other/src/mod.fire",
                "import(\"@lib\") as _lib;\nfunc bump() { _lib:bump(); }\n",
            ),
        ],
    );

    assert_eq!(app_ok(&dir), "loaded\n2 2\n");

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("lib", dir.join("link")).unwrap();
        write_file(
            &dir,
            "app/axol.toml",
            &manifest(
                "a = { path = \"../lib\" }\nb = { path = \"../link\" }\nother = { path = \"../other\" }",
            ),
        );

        assert_eq!(app_ok(&dir), "loaded\n2 2\n");
    }
}

#[test]
fn libraries_that_import_each_other_terminate() {
    let dir = workspace(
        "lib-cycle",
        &[
            ("app/axol.toml", &manifest(LIB)),
            ("app/src/main.fire", MAIN),
            ("app/src/mod.fire", "const x = \"app\";\n"),
            (
                "lib/axol.toml",
                &manifest("other = { path = \"../other\" }"),
            ),
            (
                "lib/src/mod.fire",
                "import(\"@other\") as _other;\nfunc get() { return _other:get(); }\nfunc name() { return \"lib\"; }\n",
            ),
            (
                "other/axol.toml",
                &manifest(&format!("{LIB}\napp = {{ path = \"../app\" }}")),
            ),
            (
                "other/src/mod.fire",
                "import(\"@lib\") as _lib;\nimport(\"@app\") as _app;\nfunc get() { return \"other>\" .. _lib:name() .. \">\" .. _app:x; }\n",
            ),
        ],
    );

    assert_eq!(app_ok(&dir), "other>lib>app\n");
}

#[test]
fn library_problems_are_reported() {
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let dir = workspace(
        "lib-errors",
        &[
            (
                "app/axol.toml",
                &manifest(&format!(
                    "{LIB}\nmissing = {{ path = \"../missing\" }}\nempty = {{ path = \"../empty\" }}\nbroken = {{ path = \"../broken\" }}\ngit = {{ git = \"github:a/b\", commit = \"{commit}\" }}"
                )),
            ),
            ("lib/axol.toml", &manifest("")),
            ("lib/src/mod.fire", ""),
            ("lib/src/x/mod.fire", ""),
            // Only an entry: nothing is exported.
            ("empty/axol.toml", &manifest("")),
            ("empty/src/main.fire", "func main() {}\n"),
            ("broken/axol.toml", "name = \"b\"\nversion = 1\n"),
        ],
    );

    let cases = [
        (
            "nope",
            format!(
                "library 'nope' is not in the [dependencies] of '{}'",
                shown(&dir, "app/axol.toml")
            ),
        ),
        (
            "missing",
            "library 'missing' not found: no axol.toml in '".to_string(),
        ),
        (
            "empty",
            format!(
                "library 'empty' exports nothing: no mod.fire in '{}'",
                shown(&dir, "empty/src")
            ),
        ),
        ("broken", "library 'broken': invalid '".to_string()),
        (
            "git",
            "library 'git' is not installed: run 'axol install'".to_string(),
        ),
        (
            "lib/x",
            "a library is imported whole: write \"@lib\"".to_string(),
        ),
    ];

    for (name, expected) in cases {
        write_file(
            &dir,
            "app/src/main.fire",
            &format!("import(\"@{name}\") as l;\nfunc main() {{}}\n"),
        );

        let error = app_err(&dir);
        let expected = format!("import(\"@{name}\") failed: {expected}");

        assert!(error.contains(&expected), "{expected}\n{error}");
    }

    // A dependency that is not imported is not looked for.
    write_file(&dir, "app/src/main.fire", "func main() {}\n");
    assert_eq!(app_ok(&dir), "");
}

#[test]
fn manifest_errors_give_the_line() {
    let dir = workspace(
        "lib-manifest",
        &[
            ("app/axol.toml", &manifest("lib = { version = \"v1\" }")),
            ("app/src/main.fire", "func main() {}\n"),
        ],
    );

    let error = app_err(&dir);

    assert!(
        error.contains("line 5: dependency 'lib': needs a 'path' or a 'git' field"),
        "{error}"
    );
}

#[test]
fn single_files_have_no_libraries() {
    let error = run_err(
        "lib-single-file",
        "import(\"@lib\") as lib;\nfunc main() {}\n",
    );

    assert!(
        error.contains("import(\"@lib\") failed: local imports need a project"),
        "{error}"
    );
}

#[test]
fn a_nested_project_is_only_reached_as_a_library() {
    // With the entry next to axol.toml, `/...` could reach every folder.
    let toml =
        |dependencies: &str| manifest(dependencies).replacen('\n', "\nentry = \"main.fire\"\n", 1);
    let dir = workspace(
        "lib-nested",
        &[
            ("app/axol.toml", &toml("lib = { path = \"lib\" }")),
            ("app/main.fire", MAIN),
            ("app/lib/axol.toml", &manifest("")),
            ("app/lib/src/mod.fire", "func get() { return 1; }\n"),
        ],
    );

    assert_eq!(app_ok(&dir), "1\n");

    write_file(
        &dir,
        "app/main.fire",
        "import(\"/lib/src\") as lib;\nfunc main() {}\n",
    );

    let error = app_err(&dir);
    assert!(error.contains("belongs to another project"), "{error}");
}

#[cfg(unix)]
#[test]
fn links_can_not_leave_the_package() {
    use std::os::unix::fs::symlink;

    let dir = workspace(
        "lib-links",
        &[
            ("app/axol.toml", &manifest(LIB)),
            (
                "app/src/main.fire",
                "import(\"/out\") as out;\nfunc main() {}\n",
            ),
            ("app/shared/mod.fire", "func get() { return 5; }\n"),
            ("outside/mod.fire", "func get() { return 6; }\n"),
            ("lib/axol.toml", &manifest("")),
            ("lib/src/x.fire", ""),
        ],
    );

    symlink("../../outside", dir.join("app/src/out")).unwrap();
    let error = app_err(&dir);
    assert!(error.contains("is outside the project folder"), "{error}");

    // The library's own mod.fire can't be a way out either.
    symlink("../../outside/mod.fire", dir.join("lib/src/mod.fire")).unwrap();
    write_file(&dir, "app/src/main.fire", MAIN);
    let error = app_err(&dir);
    assert!(error.contains("is outside the project folder"), "{error}");

    // A link inside the project folder is fine.
    symlink("../shared", dir.join("app/src/in")).unwrap();
    write_file(
        &dir,
        "app/src/main.fire",
        "import(\"io\") as io;\nimport(\"/in\") as shared;\nfunc main() { io:println(shared:get()); }\n",
    );
    assert_eq!(app_ok(&dir), "5\n");
}

#[test]
fn new_lib_creates_a_library() {
    let dir = temp_dir("new-lib");
    let output = run_axol(&["new", "--lib", "lib"], &dir);

    assert_clean_success(&output);
    assert_stdout_contains(&output, "lib = { path = \"../lib\" }");
    assert!(dir.join("lib/src/mod.fire").is_file());
    assert!(!dir.join("lib/src/main.fire").exists());

    let output = run_project_in(&dir.join("lib"), &[]);
    assert_failure(&output);
    assert_stderr_contains(&output, "this project is a library: nothing to run");

    // The example function works, and the library's main.fire is not seen.
    write_file(
        &dir,
        "lib/src/main.fire",
        "import(\"io\") as io;\nfunc main() { io:println(\"demo\"); }\n",
    );
    write_file(&dir, "app/axol.toml", &manifest(LIB));
    write_file(
        &dir,
        "app/src/main.fire",
        "import(\"io\") as io;\nimport(\"@lib\") as lib;\nfunc main() { io:println(lib:greet(\"Ana\"), lib.keys().contains(\"main\")); }\n",
    );

    assert_eq!(app_ok(&dir), "Hello, Ana! false\n");

    let output = run_project_in(&dir.join("lib"), &[]);
    assert_clean_success(&output);
    assert_eq!(stdout(&output), "demo\n");

    let output = run_axol(&["new", "--lib"], &dir);
    assert_failure(&output);
    assert_stderr_contains(&output, "missing library name");
}

#[test]
fn an_error_inside_a_library_points_to_its_file() {
    let dir = workspace(
        "lib-error-position",
        &[
            ("app/axol.toml", &manifest(LIB)),
            ("app/src/main.fire", MAIN),
            ("lib/axol.toml", &manifest("")),
            ("lib/src/mod.fire", "func get() {\n    return [1][5];\n}\n"),
        ],
    );

    let error = app_err(&dir);
    let expected = format!("{}:2:", shown(&dir, "lib/src/mod.fire"));

    assert!(error.contains(&expected), "{error}");
}

/// `package:path` of the file that did the `import`, wherever the program
/// starts and whoever calls it.
#[test]
fn each_package_finds_its_own_files() {
    let dir = workspace(
        "lib-package-path",
        &[
            ("app/axol.toml", &manifest(LIB)),
            (
                "app/src/main.fire",
                "import(\"io\") as io;\nimport(\"package\") as package;\nimport(\"/deep/er\") as deep;\nimport(\"@lib\") as lib;\nimport(\"os\") as os;\nfunc main() {\n    os:set_current_dir(\"..\");\n    io:println(package:path(\"a.txt\"));\n    io:println(deep:get());\n    io:println(lib:at_init);\n    io:println(lib:get());\n    io:println(lib:late());\n    io:println(lib:second());\n    const f = lib:function();\n    io:println(f(\"g\"));\n}\n",
            ),
            (
                "app/src/deep/er/mod.fire",
                "import(\"package\") as _package;\nfunc get() { return _package:path(\"./b//c.txt\"); }\n",
            ),
            (
                "app/tests/files.fire",
                "import(\"fs\") as fs;\nimport(\"package\") as package;\nfunc test_path() { if !fs:exists(package:path(\"tests/data.txt\")) { throw(\"no\"); } }\n",
            ),
            ("app/tests/data.txt", ""),
            (
                "lib/axol.toml",
                &manifest("second = { path = \"vendor/second\" }"),
            ),
            (
                "lib/src/mod.fire",
                "import(\"package\") as _package;\nimport(\"@second\") as _second;\nconst at_init = _package:path(\"d\");\nfunc get() { return _package:path(\"native/e.so\"); }\nfunc late() { return import(\"package\"):path(\"f\"); }\nfunc second() { return _second:get(); }\nfunc function() { return _package:path; }\n",
            ),
            ("lib/vendor/second/axol.toml", &manifest("")),
            (
                "lib/vendor/second/src/mod.fire",
                "import(\"package\") as _package;\nfunc get() { return _package:path(\"h\"); }\n",
            ),
        ],
    );

    let expected: Vec<String> = [
        "app/a.txt",
        "app/b/c.txt",
        "lib/d",
        "lib/native/e.so",
        "lib/f",
        "lib/vendor/second/h",
        "lib/g",
    ]
    .iter()
    .map(|path| shown(&dir, path) + "\n")
    .collect();

    // The program also leaves the folder it was started in.
    for cwd in ["app", "app/src/deep"] {
        let output = run_project_in(&dir.join(cwd), &[]);

        assert_clean_success(&output);
        assert_eq!(stdout(&output), expected.concat(), "{cwd}");
    }

    // A test is a file of the project too.
    let output = run_axol(&["test"], &dir.join("app/src/deep"));

    assert_clean_success(&output);
    assert_stdout_contains(&output, "1 passed");
}

#[test]
fn package_path_errors() {
    let dir = workspace(
        "lib-package-errors",
        &[
            ("app/axol.toml", &manifest("")),
            (
                "app/src/main.fire",
                "import(\"io\") as io;\nimport(\"os\") as os;\nimport(\"package\") as package;\nfunc main() { package:path(os:args()[0]); }\n",
            ),
        ],
    );

    for (path, expected) in [
        ("", "package:path() got an empty path"),
        ("/etc", "package:path() '/etc' is absolute"),
        (
            "a/../../b",
            "package:path() '..' is not allowed: 'a/../../b'",
        ),
    ] {
        let output = run_project_in(&dir.join("app"), &["--", path]);

        assert_failure(&output);
        assert_stderr_contains(&output, expected);
    }

    // A file without a project can import the module, and no more.
    let source = |call: &str| {
        format!(
            "import(\"io\") as io;\nimport(\"package\") as package;\nfunc main() {{ io:println(\"here\"); {call} }}\n"
        )
    };

    let output = run_source("package-no-project", &source(""));
    assert_clean_success(&output);

    let output = run_source("package-no-project-call", &source("package:path(\"a\");"));
    assert_failure(&output);
    assert_eq!(stdout(&output), "here\n");
    assert_stderr_contains(
        &output,
        "package:path() needs a project: create one with axol new",
    );
}
