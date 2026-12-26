mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::*;

// ---------------------------------------------------------------- examples

/// The folders under `dir` that are projects (hold an `axol.toml`).
fn projects_in(dir: &Path) -> Vec<PathBuf> {
    if dir.join("axol.toml").is_file() {
        return vec![dir.to_path_buf()];
    }

    let mut projects: Vec<_> = fs::read_dir(dir)
        .expect("failed to read examples")
        .map(|entry| entry.expect("failed to read examples entry").path())
        .filter(|path| path.is_dir())
        .flat_map(|path| projects_in(&path))
        .collect();

    projects.sort();
    projects
}

#[test]
fn every_example_runs() {
    let projects = projects_in(&examples_dir());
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
        // A library has nothing to run; the projects using it load it.
        if !project.join("src/main.fire").is_file() {
            assert!(project.join("src/mod.fire").is_file(), "{project:?}");
            continue;
        }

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

#[test]
fn libraries_example_uses_a_library() {
    let output = run_project_in(&examples_dir().join("libraries/game"), &[]);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "position: (4, 6)\nspeed squared: 25\n");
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
        &[("src/main.fire", "func helper() { return 1; }\n")],
    );

    assert!(
        error.contains("'src/main.fire' must declare func main"),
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
    assert!(dir.join("hello/src/main.fire").is_file());
    assert!(!dir.join("hello/src/mod.fire").exists());

    let manifest = fs::read_to_string(dir.join("hello/axol.toml")).unwrap();
    assert_eq!(
        manifest,
        "name = \"hello\"\nversion = \"0.1.0\"\nentry = \"src/main.fire\"\n"
    );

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
    write_file(&root, "src/main.fire", "func main() {}\n");

    let output = run_project_in(&root, &[]);

    assert_failure(&output);
    assert_stderr_contains(&output, "axol.toml");
    assert_stderr_contains(&output, "unknown field 'main'");

    write_file(&root, "axol.toml", "name = \"x\"\n");
    let output = run_project_in(&root, &[]);

    assert_failure(&output);
    assert_stderr_contains(&output, "version");
}

/// Runs a project whose `axol.toml` has this `entry`.
fn run_with_entry(name: &str, entry: &str, files: &[(&str, &str)]) -> std::process::Output {
    let root = write_project(name, files);
    write_file(
        &root,
        "axol.toml",
        &format!("name = \"app\"\nversion = \"1.0.0\"\nentry = \"{entry}\"\n"),
    );

    run_project_in(&root, &[])
}

const HELLO_MAIN: &str = "import(\"io\") as io;\nfunc main() { io:println(\"main\"); }\n";

#[test]
fn entry_file_comes_from_the_manifest() {
    // `/` is the folder of the entry file, whatever its name and depth.
    for entry in ["app/start.fire", "./app/start.fire", "app/cmd/start.fire"] {
        let dir = entry.trim_end_matches("/start.fire");
        let output = run_with_entry(
            "entry-custom",
            entry,
            &[
                (
                    entry,
                    "import(\"io\") as io;\nimport(\"/lib\") as lib;\nimport(\"/side\") as side;\nfunc main() { io:println(lib:x, side:y); }\n",
                ),
                (&format!("{dir}/lib/mod.fire"), "const x = 7;\n"),
                (&format!("{dir}/side.fire"), "const y = 8;\n"),
                ("src/main.fire", HELLO_MAIN),
            ],
        );

        assert_clean_success(&output);
        assert_eq!(stdout(&output), "7 8\n", "{entry}");
    }

    // Next to axol.toml.
    let output = run_with_entry(
        "entry-at-root",
        "prog.fire",
        &[
            (
                "prog.fire",
                "import(\"io\") as io;\nimport(\"/lib\") as lib;\nfunc main() { io:println(lib:x); }\n",
            ),
            ("lib/mod.fire", "const x = 7;\n"),
        ],
    );

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "7\n");
}

#[test]
fn invalid_entries_fail() {
    let cases = [
        ("src", "entry must be a file, e.g. \"src/main.fire\""),
        ("src/", "entry must be a file, e.g. \"src/main.fire\""),
        ("nope", "entry must end in .fire, got \"nope\""),
        ("src/main.txt", "entry must end in .fire"),
        ("src/mod.fire", "entry can't be a mod.fire"),
        ("mod.fire", "entry can't be a mod.fire"),
        ("../main.fire", "entry must be a file inside the project"),
        (
            "src/../../x.fire",
            "entry must be a file inside the project",
        ),
        ("/tmp/main.fire", "entry must be a file inside the project"),
        ("", "entry must not be empty"),
    ];

    for (entry, expected) in cases {
        let output = run_with_entry(
            "entry-invalid",
            entry,
            &[("src/main.fire", HELLO_MAIN), ("src/mod.fire", HELLO_MAIN)],
        );

        assert_failure(&output);
        assert_stderr_contains(&output, expected);
        assert_stderr_contains(&output, "axol.toml");
    }
}

#[cfg(unix)]
#[test]
fn entry_can_not_link_out_of_the_project() {
    let outside = write_file(&temp_dir("entry-outside"), "main.fire", HELLO_MAIN);
    let root = write_project("entry-link", &[("src/x.fire", "")]);
    std::os::unix::fs::symlink(outside, root.join("src/main.fire")).unwrap();

    let output = run_project_in(&root, &[]);

    assert_failure(&output);
    assert_stderr_contains(&output, "entry must be a file inside the project");
}

#[test]
fn a_project_with_only_the_entry_file_runs() {
    assert_eq!(
        project_ok("only-main", &[("src/main.fire", HELLO_MAIN)]),
        "main\n"
    );
}

#[test]
fn a_library_has_nothing_to_run() {
    let error = project_err("only-mod", &[("src/mod.fire", "const x = 1;\n")]);

    assert!(
        error.contains("this project is a library: nothing to run (missing src/main.fire)"),
        "{error}"
    );

    // Even when its mod.fire has a main; the path is the real entry's.
    let output = run_with_entry(
        "only-mod-custom",
        "lib/start.fire",
        &[("lib/mod.fire", HELLO_MAIN)],
    );

    assert_failure(&output);
    assert_stderr_contains(&output, "nothing to run (missing lib/start.fire)");
}

#[test]
fn a_missing_entry_file_is_reported() {
    for files in [&[][..], &[("src/other.fire", "const x = 1;\n")][..]] {
        let error = project_err("no-entry", files);

        assert!(error.contains("entry file not found"), "{error}");
        assert!(error.contains("src/main.fire"), "{error}");
    }
}

#[test]
fn the_root_module_is_not_the_entry() {
    // main.fire runs; mod.fire, without a main, loads only when imported.
    let module = "import(\"io\") as _io;\nvar _loaded = load();\nfunc load() { _io:println(\"mod loaded\"); return true; }\nconst x = 5;\nconst _hidden = 6;\n";

    let out = project_ok(
        "main-and-mod",
        &[("src/main.fire", HELLO_MAIN), ("src/mod.fire", module)],
    );
    assert_eq!(out, "main\n");

    let out = project_ok(
        "import-root",
        &[
            (
                "src/main.fire",
                "import(\"io\") as io;\nimport(\"/\") as root;\nimport(\"/sub\") as sub;\nfunc main() { io:println(root:x, sub:get()); }\n",
            ),
            ("src/mod.fire", module),
            (
                "src/sub/mod.fire",
                "import(\"/\") as _root;\nfunc get() { return _root:x; }\n",
            ),
        ],
    );
    assert_eq!(out, "mod loaded\n5 5\n");

    let error = project_err(
        "import-root-private",
        &[
            (
                "src/main.fire",
                "import(\"/\") as root;\nfunc main() { return root:_hidden; }\n",
            ),
            ("src/mod.fire", module),
        ],
    );
    assert!(error.contains("attribute not found: '_hidden'"), "{error}");
}

#[test]
fn importing_the_root_needs_its_mod_fire() {
    let error = project_err(
        "import-root-missing",
        &[("src/main.fire", "import(\"/\") as root;\nfunc main() {}\n")],
    );

    assert!(error.contains("import(\"/\") failed"), "{error}");
    assert!(
        error.contains("the project exports nothing: no mod.fire in"),
        "{error}"
    );
}

#[test]
fn the_entry_file_can_not_be_imported() {
    let expected = "the entry file can't be imported";

    // By itself, by a sibling, by a subfolder and by the root's mod.fire.
    let importers = [
        ("src/main.fire", "/main"),
        ("src/side.fire", "/main"),
        ("src/sub/mod.fire", "/main"),
        ("src/mod.fire", "/main"),
    ];

    for (importer, path) in importers {
        let import_entry = format!("import(\"{path}\") as m;\n");
        let entry_import = match importer {
            "src/main.fire" => import_entry.clone(),
            "src/side.fire" => "import(\"/side\") as s;\n".to_string(),
            "src/sub/mod.fire" => "import(\"/sub\") as s;\n".to_string(),
            _ => "import(\"/\") as s;\n".to_string(),
        };
        let main = format!("{entry_import}func main() {{}}\n");
        let mut files = vec![("src/main.fire", main.as_str())];

        if importer != "src/main.fire" {
            files.push((importer, &import_entry));
        }

        let error = project_err("import-entry", &files);

        assert!(error.contains(expected), "{importer} {path}: {error}");
    }

    // An entry with another name, too.
    let output = run_with_entry(
        "import-entry-custom",
        "app/start.fire",
        &[
            ("app/start.fire", "import(\"/x\") as x;\nfunc main() {}\n"),
            ("app/x.fire", "import(\"/start\") as s;\n"),
        ],
    );

    assert_failure(&output);
    assert_stderr_contains(&output, expected);
}

#[cfg(unix)]
#[test]
fn the_entry_file_can_not_be_imported_through_a_link() {
    let root = write_project(
        "import-entry-link",
        &[(
            "src/main.fire",
            "import(\"/alias\") as a;\nfunc main() {}\n",
        )],
    );
    std::os::unix::fs::symlink("main.fire", root.join("src/alias.fire")).unwrap();

    let output = run_project_in(&root, &[]);

    assert_failure(&output);
    assert_stderr_contains(&output, "the entry file can't be imported");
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
                "src/main.fire",
                "import(\"io\") as io;\nimport(\"/app\") as app;\nfunc main() { io:println(app:name()); }\n",
            ),
            (
                "src/app/mod.fire",
                "import(\"/app/a\") as _a;\nfunc name() { return \"app>\" .. _a:name(); }\n",
            ),
            (
                "src/app/a.fire",
                "import(\"/shared\") as _shared;\nfunc name() { return \"a>\" .. _shared:name(); }\n",
            ),
            (
                "src/shared/mod.fire",
                "import(\"/shared/deep/inner\") as _inner;\nfunc name() { return \"shared>\" .. _inner:name(); }\n",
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
                "src/main.fire",
                r#"import("io") as io;
import("/first") as first;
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
                "import(\"/counter\") as counter;\nfunc bump() { counter:bump(); }\n",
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
                "src/main.fire",
                "import(\"io\") as io;\nimport(\"/a\") as a;\nfunc main() { io:println(a:name()); }\n",
            ),
            (
                "src/a.fire",
                "import(\"/b\") as b;\nfunc name() { return \"a\"; }\n",
            ),
            (
                "src/b.fire",
                "import(\"/a\") as a;\nfunc name() { return \"b\"; }\n",
            ),
        ],
    );

    assert_eq!(out, "a\n");

    // A cycle through the root's mod.fire.
    let out = project_ok(
        "import-cycle-root",
        &[
            (
                "src/main.fire",
                "import(\"io\") as io;\nimport(\"/\") as root;\nfunc main() { io:println(root:a:back()); }\n",
            ),
            (
                "src/mod.fire",
                "import(\"/a\") as a;\nfunc tag() { return \"root\"; }\n",
            ),
            (
                "src/a.fire",
                "import(\"/\") as root;\nfunc back() { return root:tag(); }\n",
            ),
        ],
    );

    assert_eq!(out, "root\n");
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
            "src/main.fire",
            "import(\"/missing\") as m;\nfunc main() {}\n",
        )],
    );

    assert!(error.contains("import(\"/missing\") failed"), "{error}");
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
    for path in ["/x", "/x/y", "/"] {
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
        ("/util.fire", "import paths never end in .fire"),
        ("../util", "'..' is not allowed in import paths"),
        ("/a/../util", "'..' is not allowed in import paths"),
        ("util/x", "must start with"),
    ];

    for (path, expected) in cases {
        let error = project_err(
            "import-bad-path",
            &[
                (
                    "src/main.fire",
                    &format!("import(\"{path}\") as m;\nfunc main() {{}}\n"),
                ),
                ("src/util.fire", "const x = 1;\n"),
            ],
        );

        assert!(error.contains(expected), "{path}: {error}");
    }
}

#[test]
fn dot_slash_paths_fail_in_every_file() {
    let expected = "import(\"./x\") failed: './' is not allowed in import paths: import from the project root with '/...'";
    let import_x = "import(\"./x\") as x;\n";
    let main_x = format!("{import_x}func main() {{}}\n");
    let main_side = "import(\"/side\") as s;\nfunc main() {}\n";
    let main_sub = "import(\"/sub\") as s;\nfunc main() {}\n";

    // In the entry, in another file and in a mod.fire, with an x.fire next
    // to each of them.
    let cases = [
        vec![("src/main.fire", main_x.as_str())],
        vec![("src/main.fire", main_side), ("src/side.fire", import_x)],
        vec![("src/main.fire", main_sub), ("src/sub/mod.fire", import_x)],
    ];

    for mut files in cases {
        files.push(("src/x.fire", "const a = 1;\n"));
        files.push(("src/sub/x.fire", "const a = 1;\n"));

        let error = project_err("import-dot-slash", &files);

        assert!(error.contains(expected), "{files:?}: {error}");
    }

    // In a single file, too.
    let error = run_err("import-dot-slash-single", &main_x);

    assert!(error.contains(expected), "{error}");
}

const SQUARE: &str = "func area(side) { return side * side; }\n";

#[test]
fn a_mod_fire_imports_its_private_files_from_the_root() {
    let out = project_ok(
        "import-own-private",
        &[
            (
                "src/main.fire",
                "import(\"io\") as io;\nimport(\"/geometry\") as geometry;\nfunc main() { io:println(geometry:square_area(3)); }\n",
            ),
            (
                "src/geometry/mod.fire",
                "import(\"/geometry/square\") as _square;\n_square:area as square_area;\n",
            ),
            ("src/geometry/square.fire", SQUARE),
        ],
    );

    assert_eq!(out, "9\n");
}

/// An import inside a function belongs to the file that declares the
/// function, whichever file calls it.
#[test]
fn imports_inside_functions_belong_to_their_file() {
    let geometry = (
        "src/geometry/mod.fire",
        "func area(side) { return import(\"/geometry/square\"):area(side); }\nfunc call(f) { return f(); }\n",
    );
    let square = ("src/geometry/square.fire", SQUARE);

    let out = project_ok(
        "import-late",
        &[
            (
                "src/main.fire",
                "import(\"io\") as io;\nimport(\"/geometry\") as geometry;\nfunc main() { io:println(geometry:area(3)); }\n",
            ),
            geometry,
            square,
        ],
    );

    assert_eq!(out, "9\n");

    // main.fire can't, even when geometry/ is what calls its function.
    for body in ["load();", "geometry:call(load);"] {
        let error = project_err(
            "import-late-private",
            &[
                (
                    "src/main.fire",
                    &format!(
                        "import(\"/geometry\") as geometry;\nfunc load() {{ return import(\"/geometry/square\"); }}\nfunc main() {{ {body} }}\n"
                    ),
                ),
                geometry,
                square,
            ],
        );

        assert!(
            error.contains("square.fire is private to its folder"),
            "{body}: {error}"
        );
    }
}

#[test]
fn file_and_folder_with_the_same_name_are_ambiguous() {
    let error = project_err(
        "import-ambiguous",
        &[
            ("src/main.fire", "import(\"/x\") as x;\nfunc main() {}\n"),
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
    let error = project_err(
        "import-private-file",
        &[
            (
                "src/main.fire",
                "import(\"/shapes/circle\") as c;\nfunc main() {}\n",
            ),
            (
                "src/shapes/mod.fire",
                "import(\"/shapes/circle\") as _circle;\n",
            ),
            ("src/shapes/circle.fire", "const r = 1;\n"),
        ],
    );

    assert!(
        error.contains("circle.fire is private to its folder"),
        "{error}"
    );

    // A root file, from a subfolder.
    let error = project_err(
        "import-private-root-file",
        &[
            (
                "src/main.fire",
                "import(\"/sub\") as sub;\nfunc main() {}\n",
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
            ("src/main.fire".to_string(), format!("{IO}import(\"/m\") as m;\nfunc main() {{ {body} }}\n")),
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

const COUNTER_LIB: &str = "var counter = 1;\nvar list = [1];\nconst fixed = [1];\nvar point = P:{x = 1};\ntype P { var x: int; }\nfunc bump() { counter += 1; counter++; return counter; }\nfunc replace() { list = [7]; }\n";

#[test]
fn members_of_an_imported_module_can_not_be_assigned() {
    let assignments = [
        "lib:counter = 50;",
        "lib:counter += 1;",
        "lib:counter -= 1;",
        "lib:counter++;",
        "lib:counter--;",
        "lib:list = [];",
        "lib:fixed = [];",
        "lib:bump = nil;",
        "lib[\"counter\"] = 1;",
        "var other = lib; other:counter = 1;",
        "var a = 0; a, lib:counter = 1, 2;",
    ];

    for assignment in assignments {
        let error = project_err(
            "import-assign",
            &[
                (
                    "src/main.fire",
                    &format!("import(\"/lib\") as lib;\nfunc main() {{ {assignment} }}\n"),
                ),
                ("src/lib.fire", COUNTER_LIB),
            ],
        );

        assert!(
            error.contains("cannot assign to a const field or member"),
            "{assignment}: {error}"
        );
    }

    let error = run_err(
        "import-assign-std",
        "import(\"math\") as math;\nfunc main() { math:pi = 3.0f64; }\n",
    );
    assert!(
        error.contains("cannot assign to a const field or member"),
        "{error}"
    );
}

#[test]
fn an_imported_module_shows_its_changes_and_its_values_can_change() {
    let out = project_ok(
        "import-live",
        &[
            (
                "src/main.fire",
                r#"import("io") as io;
import("/lib") as lib;
import("/other") as other;

func main() {
    io:println(lib:counter, lib:bump(), lib:counter, other:read());

    lib:list.push(2);
    lib:list[0] = 5;
    lib:fixed.push(2);
    lib:point.x = 4;
    io:println(lib:list, lib:fixed, lib:point.x, other:list());

    lib:replace();
    io:println(lib:list, other:list());

    lib:list.freeze();
    io:println(try lib:list.push(1) else "frozen");
    io:println(lib.keys().contains("counter"));
}
"#,
            ),
            ("src/lib.fire", COUNTER_LIB),
            (
                "src/other.fire",
                "import(\"/lib\") as _lib;\nfunc read() { return _lib:counter; }\nfunc list() { return _lib:list; }\n",
            ),
        ],
    );

    assert_eq!(
        out,
        "1 3 3 3\n[5, 2] [1, 2] 4 [5, 2]\n[7] [7]\nfrozen\ntrue\n"
    );
}

#[test]
fn reexport_through_a_private_import() {
    let out = project_ok(
        "import-reexport",
        &[
            (
                "src/main.fire",
                "import(\"io\") as io;\nimport(\"/api\") as api;\nfunc main() { io:println(api:foo(), api:version); }\n",
            ),
            (
                "src/api/mod.fire",
                "import(\"/api/myfile\") as _myfile;\n_myfile:foo as foo;\nconst version = \"1\";\n",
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
                "src/main.fire",
                "import(\"io\") as io;\nimport(\"/geo\") as geo;\nfunc main() { io:println(geo:Point(1, 2)); }\n",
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
                "src/main.fire",
                "import(\"/broken\") as broken;\nfunc main() { broken:fail(); }\n",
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
        &[("src/main.fire", "func main() {\n    var x = 1\n}\n")],
    );

    assert!(error.starts_with("error: missing ';'"), "{error}");
    assert!(error.contains(" --> src/main.fire:2:"), "{error}");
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
            "src/main.fire",
            "import(\"io\") as io;\nimport(\"threads\") as threads;\n\nfunc work() {\n    return [1][5];\n}\n\nfunc main() {\n    var t = threads:spawn(work);\n    t.join();\n}\n",
        )],
    );

    assert!(error.starts_with("error: index out of bounds\n"), "{error}");
    assert!(error.contains(" --> src/main.fire:5:"), "{error}");
    assert!(error.contains("^ index 5, length 1"), "{error}");
    assert!(error.contains("= stack trace:\n"), "{error}");
    assert!(
        error.contains("      in work at src/main.fire:5:"),
        "{error}"
    );
    assert!(
        error.contains("      in main at src/main.fire:10:"),
        "{error}"
    );
}

/// Runs `source` as `main.fire` in its own folder; returns stderr.
fn single_file_err(name: &str, source: &str) -> String {
    let dir = temp_dir(name);
    write_file(&dir, "main.fire", source);

    let output = run_axol(&["run", "main.fire"], &dir);
    assert_failure(&output);

    stderr(&output)
}

#[test]
fn the_stack_trace_has_every_call() {
    assert_eq!(
        single_file_err(
            "error-calls",
            "func a() {\n    throw(\"x\");\n}\nfunc b() {\n    a();\n}\nfunc main() {\n    b();\n}\n",
        ),
        "\
error: x
 --> main.fire:2:5
  |
2 |     throw(\"x\");
  |     ^
  |
  = stack trace:
      in a at main.fire:2:5
      in b at main.fire:5:5
      in main at main.fire:8:5
"
    );
}

#[test]
fn a_repeated_call_is_shown_once_with_its_count() {
    let trace = |name: &str, source: &str| {
        let error = single_file_err(name, source);
        let (_, trace) = error.split_once("= stack trace:\n").expect(&error);

        trace.to_string()
    };

    // f(3), f(2), f(1) call the next one; f(0) fails.
    assert_eq!(
        trace(
            "error-recursion",
            "func f(n) {\n    if n == 0 { throw(\"end\"); }\n    f(n - 1);\n}\nfunc main() { f(3); }\n",
        ),
        "      in f at main.fire:2:17\n      in f at main.fire:3:5 (3 times)\n      in main at main.fire:5:15\n"
    );

    // Through a method that calls its function.
    assert_eq!(
        trace(
            "error-recursion-method",
            "func f(n) {\n    if n == 0 { throw(\"end\"); }\n    [n - 1].maps(f);\n}\nfunc main() { f(3); }\n",
        ),
        "      in f at main.fire:2:17\n      in f at main.fire:3:5 (3 times)\n      in main at main.fire:5:15\n"
    );

    // Two functions that call each other.
    assert_eq!(
        trace(
            "error-recursion-mutual",
            "func a(n) {\n    b(n);\n}\nfunc b(n) {\n    if n == 0 { throw(\"end\"); }\n    a(n - 1);\n}\nfunc main() { a(3); }\n",
        ),
        "      in b at main.fire:5:17\n      in a at main.fire:2:5 (4 times)\n      in b at main.fire:6:5 (3 times)\n      in main at main.fire:8:15\n"
    );
}

#[test]
fn endless_recursion_is_an_error() {
    let source = "func f(n) { return f(n + 1); }\nfunc main() { f(0); }\n";

    assert_eq!(
        single_file_err("error-overflow", source),
        "\
error: stack overflow: too many calls are waiting to return
 --> main.fire:1:20
  |
1 | func f(n) { return f(n + 1); }
  |                    ^
  |
  = stack trace:
      in f at main.fire:1:20 (50 times)
"
    );

    assert_eq!(
        run_ok(
            "error-overflow-try",
            "import(\"io\") as io;\nfunc f(n) { return f(n + 1); }\nfunc main() { io:println(try f(0) else \"caught\"); }\n",
        ),
        "caught\n"
    );
}

#[test]
fn compile_error_in_an_imported_module_names_the_import() {
    let error = project_err(
        "error-import-syntax",
        &[
            (
                "src/main.fire",
                "import(\"/broken\") as broken;\nfunc main() {}\n",
            ),
            ("src/broken.fire", "func f() {\n    var a = 1\n}\n"),
        ],
    );

    assert!(error.contains(" --> src/broken.fire:2:"), "{error}");
    assert!(
        error.contains("= note: imported from src/main.fire:1:"),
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
        assert_eq!(
            stdout(&output),
            concat!("Axol ", env!("CARGO_PKG_VERSION"), "\n")
        );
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
