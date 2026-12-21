mod common;

use std::fs;

use common::*;

// ---------------------------------------------------------------- examples

/// The example folders that are projects (hold an `axol.toml`).
fn example_projects() -> Vec<std::path::PathBuf> {
    let mut projects: Vec<_> = fs::read_dir(examples_dir())
        .expect("failed to read examples")
        .map(|entry| entry.expect("failed to read examples entry").path())
        .filter(|path| path.join("axol.toml").is_file())
        .collect();

    projects.sort();
    projects
}

#[test]
fn every_example_runs() {
    let projects = example_projects();
    let mut ran = 0;

    // Single files: every .fire outside a project with a main.
    for example in fire_files(&examples_dir()) {
        if projects.iter().any(|project| example.starts_with(project)) {
            continue;
        }

        let source = fs::read_to_string(&example).expect("failed to read example");

        if !source.contains("func main") {
            continue;
        }

        assert_clean_success(&run_file(&example));
        ran += 1;
    }

    for project in &projects {
        assert_clean_success(&run_project_in(project, &[]));
        ran += 1;
    }

    assert!(!projects.is_empty(), "expected an example project");
    assert!(ran >= 3, "expected at least 3 runnable examples, ran {ran}");
}

#[test]
fn hello_example_prints_greeting() {
    let output = run_file(&examples_dir().join("hello.fire"));

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "hello from axol\n");
}

#[test]
fn project_example_prints_areas() {
    let expected = "square: 9\nrectangle: 10\nshapes known: 2\n";
    let project = examples_dir().join("project");

    let output = run_project_in(&project, &[]);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), expected);

    // From a folder inside the project, too.
    let output = run_project_in(&project.join("src/geometry"), &[]);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), expected);
}

// ---------------------------------------------------------------- run

#[test]
fn program_without_main_fails() {
    let dir = temp_dir("no-main");
    let file = write_file(&dir, "no_main.fire", "func helper() { return 1; }\n");

    let output = run_file(&file);

    assert_failure(&output);
    assert_stderr_contains(&output, "must declare func main");

    let error = project_err(
        "no-main-project",
        &[("src/mod.fire", "func helper() { return 1; }\n")],
    );

    assert!(
        error.contains("mod.fire' must declare func main"),
        "{error}"
    );
}

#[test]
fn statements_at_top_level_are_rejected() {
    let error = run_err("statements", "import(\"io\") as io;\nio:println(1 + 2);\n");

    assert!(
        error.contains("program mode only accepts declarations"),
        "{error}"
    );
}

#[test]
fn run_outside_a_project_fails() {
    let dir = temp_dir("no-project");
    let output = run_axol(&["run"], &dir);

    assert_failure(&output);
    assert_stderr_contains(&output, "no axol.toml found in");
    assert_stderr_contains(&output, "axol new <name>");
}

#[test]
fn run_missing_file_fails() {
    let dir = temp_dir("missing-file");
    let output = run_axol(&["run", "nope.fire"], &dir);

    assert_failure(&output);
    assert_stderr_contains(&output, "nope.fire");
}

#[test]
fn run_a_file_that_is_not_fire_fails() {
    let dir = temp_dir("not-fire");
    let output = run_axol(&["run", "prog"], &dir);

    assert_failure(&output);
    assert_stderr_contains(&output, "'prog' is not a .fire file");
}

#[test]
fn script_flags_are_gone() {
    let dir = temp_dir("no-script");
    let file = write_file(&dir, "a.fire", "func main() {}\n");
    let file = file.to_string_lossy().into_owned();

    for flag in ["--script", "-s"] {
        let output = run_axol(&["run", flag, &file], &dir);

        assert_clean_success(&output);
        assert_stdout_contains(&output, "USAGE:");
    }
}

// ---------------------------------------------------------------- projects

#[test]
fn new_creates_a_project_that_says_hello() {
    let dir = temp_dir("new");

    let output = run_axol(&["new", "hello"], &dir);

    assert_clean_success(&output);
    assert!(dir.join("hello/axol.toml").is_file());
    assert!(dir.join("hello/src/mod.fire").is_file());

    let output = run_project_in(&dir.join("hello"), &[]);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "Hello, world!\n");

    // Not over an existing folder.
    let output = run_axol(&["new", "hello"], &dir);

    assert_failure(&output);
    assert_stderr_contains(&output, "already exists");

    let output = run_axol(&["new"], &dir);

    assert_failure(&output);
    assert_stderr_contains(&output, "missing project name");
}

#[test]
fn manifest_errors_are_reported() {
    let root = temp_dir("bad-manifest");
    write_file(
        &root,
        "axol.toml",
        "name = \"x\"\nversion = \"1\"\nmain = \"a\"\n",
    );
    write_file(&root, "src/mod.fire", "func main() {}\n");

    let output = run_project_in(&root, &[]);

    assert_failure(&output);
    assert_stderr_contains(&output, "axol.toml");
    assert_stderr_contains(&output, "unknown field 'main'");

    write_file(&root, "axol.toml", "name = \"x\"\n");
    let output = run_project_in(&root, &[]);

    assert_failure(&output);
    assert_stderr_contains(&output, "version");
}

#[test]
fn entry_folder_comes_from_the_manifest() {
    let root = temp_dir("entry-folder");
    write_file(
        &root,
        "axol.toml",
        "name = \"app\"\nversion = \"1.0.0\"\nentry = \"app\"\n",
    );
    write_file(
        &root,
        "app/mod.fire",
        "import(\"io\") as io;\nimport(\"/lib\") as lib;\nfunc main() { io:println(lib:x); }\n",
    );
    write_file(&root, "app/lib/mod.fire", "const x = 7;\n");

    let output = run_project_in(&root, &[]);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "7\n");

    // A project whose entry folder has no mod.fire.
    write_file(&root, "axol.toml", "name = \"app\"\nversion = \"1.0.0\"\n");
    let output = run_project_in(&root, &[]);

    assert_failure(&output);
    assert_stderr_contains(&output, "does not exist");
}

// ---------------------------------------------------------------- io output

#[test]
fn io_prints_values_exactly() {
    let dir = temp_dir("io-print");
    let file = write_file(
        &dir,
        "print.fire",
        r#"import("io") as io;

type Point {
    var x: int;
    var y: int;
}

type Named {
    var name: string;

    func __string(self) {
        return "Named(" .. self.name .. ")";
    }
}

func main() {
    io:println(1, "a", true, nil, 1.5);
    io:println(["a", 1]);
    io:println({"a" = 1, 2 = [3]});
    io:println(Named:{name = "n"});
    io:println([Named:{name = "inner"}]);
    io:println(Point:{x = 1, y = 2});
    io:print("x", 2);
    io:print("\n");
    var v = [1];
    v[0] = v;
    io:println(v);
}
"#,
    );

    let output = run_file(&file);

    assert_clean_success(&output);
    assert_eq!(
        stdout(&output),
        "1 a true nil 1.5\n\
         [\"a\", 1]\n\
         {\"a\" = 1, 2 = [3]}\n\
         Named(n)\n\
         [Named(inner)]\n\
         object {x = 1, y = 2}\n\
         x 2\n\
         [<cycle>]\n"
    );
}

#[test]
fn object_without_str_hides_methods() {
    let dir = temp_dir("io-object");
    let file = write_file(
        &dir,
        "object.fire",
        r#"import("io") as io;

type Point {
    var x: int;
    var y: int;

    func sum(self) { return self.x + self.y; }
}

func main() {
    io:println(Point:{x = 1, y = 2});
}
"#,
    );

    let output = run_file(&file);

    assert_clean_success(&output);
    assert!(stdout(&output).starts_with("object {"));
    assert_eq!(stdout(&output), "object {x = 1, y = 2}\n");
}

#[test]
fn eprintln_writes_to_stderr_only() {
    let dir = temp_dir("io-eprint");
    let file = write_file(
        &dir,
        "eprint.fire",
        "import(\"io\") as io;\nfunc main() { io:eprintln(\"oops\", [1, \"a\"]); io:eprint(\"x\"); }\n",
    );

    let output = run_file(&file);

    assert!(output.status.success(), "stderr:\n{}", stderr(&output));
    assert_eq!(stdout(&output), "");
    assert_eq!(stderr(&output), "oops [1, \"a\"]\nx");
}

#[test]
fn io_functions_without_arguments_reject_them() {
    let dir = temp_dir("io-args");
    let file = write_file(
        &dir,
        "args.fire",
        "import(\"io\") as io;\nfunc main() { io:flush(1); }\n",
    );

    let output = run_file(&file);

    assert_failure(&output);
    assert_stderr_contains(&output, "io:flush() takes no arguments");
}

// ---------------------------------------------------------------- io input

#[test]
fn read_line_distinguishes_empty_lines_from_eof() {
    let dir = temp_dir("io-read-line");
    let file = write_file(
        &dir,
        "read_line.fire",
        r#"import("io") as io;

func main() {
    io:println([io:read_line(), io:read_line(), io:read_line()]);
}
"#,
    );
    let file = file.to_string_lossy().into_owned();

    let output = run_axol_with_stdin(&["run", &file], &dir, "abc\n\n");

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "[\"abc\", \"\", nil]\n");

    let output = run_axol_with_stdin(&["run", &file], &dir, "crlf\r\nlast");

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "[\"crlf\", \"last\", nil]\n");
}

#[test]
fn read_all_reads_the_whole_input() {
    let dir = temp_dir("io-read-all");
    let file = write_file(
        &dir,
        "read_all.fire",
        "import(\"io\") as io;\nfunc main() { io:println([io:read_all()]); }\n",
    );
    let file = file.to_string_lossy().into_owned();

    let output = run_axol_with_stdin(&["run", &file], &dir, "one\ntwo\n");

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "[\"one\\ntwo\\n\"]\n");
}

#[test]
fn read_byte_returns_bytes_then_nil() {
    let dir = temp_dir("io-read-byte");
    let file = write_file(
        &dir,
        "read_byte.fire",
        "import(\"io\") as io;\nfunc main() { io:println(io:read_byte(), io:read_byte(), io:read_byte()); }\n",
    );
    let file = file.to_string_lossy().into_owned();

    let output = run_axol_with_stdin(&["run", &file], &dir, "AB");

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "65 66 nil\n");
}

// ---------------------------------------------------------------- import

const IO: &str = "import(\"io\") as io;\n";

#[test]
fn folders_files_and_root_paths() {
    let out = project_ok(
        "import-paths",
        &[
            (
                "src/mod.fire",
                "import(\"io\") as io;\nimport(\"./app\") as app;\nfunc main() { io:println(app:name()); }\n",
            ),
            (
                "src/app/mod.fire",
                "import(\"./a\") as _a;\nfunc name() { return \"app>\" .. _a:name(); }\n",
            ),
            (
                "src/app/a.fire",
                "import(\"/shared\") as _shared;\nfunc name() { return \"a>\" .. _shared:name(); }\n",
            ),
            (
                "src/shared/mod.fire",
                "import(\"./deep/inner\") as _inner;\nfunc name() { return \"shared>\" .. _inner:name(); }\n",
            ),
            (
                "src/shared/deep/inner/mod.fire",
                "func name() { return \"inner\"; }\n",
            ),
        ],
    );

    assert_eq!(out, "app>a>shared>inner\n");
}

#[test]
fn module_imported_twice_is_loaded_once() {
    let out = project_ok(
        "import-cache",
        &[
            (
                "src/mod.fire",
                r#"import("io") as io;
import("./first") as first;
import("/second") as second;

func main() {
    first:bump();
    first:bump();
    io:println(second:count());
}
"#,
            ),
            (
                "src/counter/mod.fire",
                r#"import("io") as _io;

var count = 0;
var _loaded = load();

func load() {
    _io:println("counter loaded");
    return true;
}

func bump() { count += 1; }
func get() { return count; }
"#,
            ),
            (
                "src/first.fire",
                "import(\"./counter\") as counter;\nfunc bump() { counter:bump(); }\n",
            ),
            (
                "src/second.fire",
                "import(\"/counter\") as counter;\nfunc count() { return counter:get(); }\n",
            ),
        ],
    );

    assert_eq!(out, "counter loaded\n2\n");
}

#[test]
fn cyclic_import_terminates() {
    let out = project_ok(
        "import-cycle",
        &[
            (
                "src/mod.fire",
                "import(\"io\") as io;\nimport(\"./a\") as a;\nfunc main() { io:println(a:name()); }\n",
            ),
            (
                "src/a.fire",
                "import(\"./b\") as b;\nfunc name() { return \"a\"; }\n",
            ),
            (
                "src/b.fire",
                "import(\"./a\") as a;\nfunc name() { return \"b\"; }\n",
            ),
        ],
    );

    assert_eq!(out, "a\n");

    // A cycle back to the entry gets the entry itself.
    let out = project_ok(
        "import-cycle-entry",
        &[
            (
                "src/mod.fire",
                "import(\"io\") as io;\nimport(\"./a\") as a;\nfunc tag() { return \"entry\"; }\nfunc main() { io:println(a:back()); }\n",
            ),
            (
                "src/a.fire",
                "import(\"/\") as root;\nfunc back() { return root:tag(); }\n",
            ),
        ],
    );

    assert_eq!(out, "entry\n");
}

#[test]
fn unknown_std_module_fails() {
    let error = run_err("import-unknown", "import(\"nope\") as n;\nfunc main() {}\n");

    assert!(error.contains("module 'nope' not found"), "{error}");
}

#[test]
fn missing_local_module_fails() {
    let error = project_err(
        "import-missing",
        &[(
            "src/mod.fire",
            "import(\"./missing\") as m;\nfunc main() {}\n",
        )],
    );

    assert!(error.contains("import(\"./missing\") failed"), "{error}");
    assert!(
        error.contains("module not found: no missing.fire or missing/mod.fire"),
        "{error}"
    );
}

#[test]
fn import_requires_a_string() {
    let error = run_err("import-not-string", "import(1) as m;\nfunc main() {}\n");

    assert!(error.contains("import() expected a string path"), "{error}");
}

#[test]
fn single_files_import_only_the_std() {
    for path in ["./x", "/x", "./x/y"] {
        let source = format!("{IO}import(\"{path}\") as x;\nfunc main() {{}}\n");
        let error = run_err("import-single-file", &source);

        assert!(
            error.contains("local imports need a project: create one with axol new"),
            "{error}"
        );
    }
}

#[test]
fn bad_import_paths_fail() {
    let cases = [
        ("./util.fire", "import paths never end in .fire"),
        ("/util.fire", "import paths never end in .fire"),
        ("../util", "'..' is not allowed in import paths"),
        ("./a/../util", "'..' is not allowed in import paths"),
        ("util/x", "must start with"),
    ];

    for (path, expected) in cases {
        let error = project_err(
            "import-bad-path",
            &[
                (
                    "src/mod.fire",
                    &format!("import(\"{path}\") as m;\nfunc main() {{}}\n"),
                ),
                ("src/util.fire", "const x = 1;\n"),
            ],
        );

        assert!(error.contains(expected), "{path}: {error}");
    }
}

#[test]
fn file_and_folder_with_the_same_name_are_ambiguous() {
    let error = project_err(
        "import-ambiguous",
        &[
            ("src/mod.fire", "import(\"./x\") as x;\nfunc main() {}\n"),
            ("src/x.fire", "const a = 1;\n"),
            ("src/x/mod.fire", "const a = 2;\n"),
        ],
    );

    assert!(
        error.contains("ambiguous: both x.fire and x/mod.fire exist"),
        "{error}"
    );
}

#[test]
fn files_are_private_to_their_folder() {
    // shapes/circle.fire is not a mod.fire: only shapes/ can import it.
    for path in ["./shapes/circle", "/shapes/circle"] {
        let error = project_err(
            "import-private-file",
            &[
                (
                    "src/mod.fire",
                    &format!("import(\"{path}\") as c;\nfunc main() {{}}\n"),
                ),
                ("src/shapes/mod.fire", "import(\"./circle\") as _circle;\n"),
                ("src/shapes/circle.fire", "const r = 1;\n"),
            ],
        );

        assert!(
            error.contains("circle.fire is private to its folder"),
            "{path}: {error}"
        );
    }

    // A root file, from a subfolder.
    let error = project_err(
        "import-private-root-file",
        &[
            (
                "src/mod.fire",
                "import(\"./sub\") as sub;\nfunc main() {}\n",
            ),
            ("src/helper.fire", "const x = 1;\n"),
            ("src/sub/mod.fire", "import(\"/helper\") as h;\n"),
        ],
    );

    assert!(
        error.contains("helper.fire is private to its folder"),
        "{error}"
    );
}

#[test]
fn underscore_names_are_not_exported() {
    let files = |body: &str| {
        [
            ("src/mod.fire".to_string(), format!("{IO}import(\"./m\") as m;\nfunc main() {{ {body} }}\n")),
            (
                "src/m/mod.fire".to_string(),
                "import(\"io\") as io;\nimport(\"math\") as _math;\nconst _secret = 1;\nconst __dunder = 2;\nfunc _hidden() { return 3; }\nconst shown = 4;\nfunc visible() { return _secret + __dunder + _hidden(); }\n"
                    .to_string(),
            ),
        ]
    };

    let run = |name: &str, body: &str| {
        let files = files(body);
        let refs: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, s)| (p.as_str(), s.as_str()))
            .collect();
        let root = write_project(name, &refs);
        run_project_in(&root, &[])
    };

    // Public names, `as io` included.
    let output = run(
        "privacy-ok",
        "io:println(m:shown, m:visible()); m:io:println(\"via m\");",
    );
    assert_clean_success(&output);
    assert_eq!(stdout(&output), "4 6\nvia m\n");

    // Private names fail exactly like a missing member.
    for name in ["_secret", "__dunder", "_hidden", "_math", "nope"] {
        let output = run("privacy-hidden", &format!("io:println(m:{name});"));

        assert_failure(&output);
        assert_stderr_contains(&output, &format!("attribute not found: '{name}'"));
    }
}

#[test]
fn reexport_through_a_private_import() {
    let out = project_ok(
        "import-reexport",
        &[
            (
                "src/mod.fire",
                "import(\"io\") as io;\nimport(\"./api\") as api;\nfunc main() { io:println(api:foo(), api:version); }\n",
            ),
            (
                "src/api/mod.fire",
                "import(\"./myfile\") as _myfile;\n_myfile:foo as foo;\nconst version = \"1\";\n",
            ),
            ("src/api/myfile.fire", "func foo() { return \"foo!\"; }\n"),
        ],
    );

    assert_eq!(out, "foo! 1\n");
}

#[test]
fn special_methods_are_not_private() {
    let out = project_ok(
        "import-special-methods",
        &[
            (
                "src/mod.fire",
                "import(\"io\") as io;\nimport(\"./geo\") as geo;\nfunc main() { io:println(geo:Point(1, 2)); }\n",
            ),
            (
                "src/geo/mod.fire",
                "type Point {\n    var x: int;\n    var y: int;\n    func __new(x, y) { return Point:{x = x, y = y}; }\n    func __string(self) { return \"P\"; }\n}\n",
            ),
        ],
    );

    assert_eq!(out, "P\n");
}

#[test]
fn error_in_imported_module_points_to_that_module() {
    let error = project_err(
        "import-error",
        &[
            (
                "src/mod.fire",
                "import(\"./broken\") as broken;\nfunc main() { broken:fail(); }\n",
            ),
            (
                "src/broken.fire",
                "type P { var x: int; }\n\nfunc fail() {\n    var p = P:{x = 1};\n    return p.missing;\n}\n",
            ),
        ],
    );

    assert!(error.contains("broken.fire:5:"), "{error}");
    assert!(error.contains("attribute not found: 'missing'"), "{error}");
}

// ---------------------------------------------------------------- errors

#[test]
fn runtime_error_is_rendered_like_rustc() {
    // A single file: its path is relative to the current folder.
    let dir = temp_dir("error-position");
    write_file(
        &dir,
        "bad.fire",
        "type P { var y: int; }\n\nfunc main() {\n    var p = P:{y = 1};\n    return p.x;\n}\n",
    );

    let output = run_axol(&["run", "bad.fire"], &dir);

    assert_failure(&output);
    assert_eq!(
        stderr(&output),
        "error: attribute not found: 'x'\n --> bad.fire:5:12\n  |\n5 |     return p.x;\n  |            ^\n"
    );
}

#[test]
fn syntax_error_shows_the_detail_at_the_caret() {
    let error = project_err(
        "error-syntax",
        &[("src/mod.fire", "func main() {\n    var x = 1\n}\n")],
    );

    assert!(error.starts_with("error: missing ';'"), "{error}");
    assert!(error.contains(" --> src/mod.fire:2:"), "{error}");
    assert!(error.contains("2 |     var x = 1\n"), "{error}");
    assert!(error.contains("^ expected ';'"), "{error}");
    assert!(!error.contains("multiple errors"), "{error}");
}

#[test]
fn errors_across_a_native_call_show_a_stack_trace() {
    // The thread's error comes back through t.join(), a native call.
    let error = project_err(
        "error-trace",
        &[(
            "src/mod.fire",
            "import(\"io\") as io;\nimport(\"threads\") as threads;\n\nfunc work() {\n    return [1][5];\n}\n\nfunc main() {\n    var t = threads:spawn(work);\n    t.join();\n    io:println(t.get());\n}\n",
        )],
    );

    assert!(error.starts_with("error: index out of bounds\n"), "{error}");
    assert!(error.contains(" --> src/mod.fire:5:"), "{error}");
    assert!(error.contains("^ index 5, length 1"), "{error}");
    assert!(error.contains("= stack trace:\n"), "{error}");
    assert!(
        error.contains("      in work at src/mod.fire:5:"),
        "{error}"
    );
    assert!(
        error.contains("      in main at src/mod.fire:10:"),
        "{error}"
    );
}

#[test]
fn compile_error_in_an_imported_module_names_the_import() {
    let error = project_err(
        "error-import-syntax",
        &[
            (
                "src/mod.fire",
                "import(\"./broken\") as broken;\nfunc main() {}\n",
            ),
            ("src/broken.fire", "func f() {\n    var a = 1\n}\n"),
        ],
    );

    assert!(error.contains(" --> src/broken.fire:2:"), "{error}");
    assert!(
        error.contains("= note: imported from src/mod.fire:1:"),
        "{error}"
    );
    assert!(!error.contains("stack trace"), "{error}");
}

#[test]
fn each_message_is_printed_once() {
    let error = run_err(
        "error-once",
        "import(\"io\") as io;\nimport(\"math\") as math;\nfunc main() { io:println(math:sqrt(\"x\")); }\n",
    );

    assert_eq!(error.matches("math:sqrt()").count(), 1, "{error}");
    assert_eq!(error.matches("error:").count(), 1, "{error}");
}

// ---------------------------------------------------------------- commands

#[test]
fn version_prints_axol_version() {
    for arg in ["version", "-v", "--version"] {
        let output = run_axol(&[arg], &manifest_dir());

        assert_clean_success(&output);
        assert_eq!(stdout(&output), "Axol 0.1.0\n");
    }
}

#[test]
fn no_arguments_prints_help() {
    let output = run_axol(&[], &manifest_dir());

    assert_clean_success(&output);
    assert_stdout_contains(&output, "USAGE:");
    assert_stdout_contains(&output, "new <name>");
    assert_stdout_contains(&output, "run <file.fire>");
}
