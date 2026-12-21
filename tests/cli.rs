mod common;

use std::fs;

use common::*;

// ---------------------------------------------------------------- examples

#[test]
fn every_example_with_main_runs() {
    let examples = fire_files(&examples_dir());
    let mut ran = 0;

    for example in examples {
        let source = fs::read_to_string(&example).expect("failed to read example");

        if !source.contains("func main") {
            continue;
        }

        let output = run_file(&example);

        assert_clean_success(&output);
        ran += 1;
    }

    assert!(ran >= 3, "expected at least 3 runnable examples, ran {ran}");
}

#[test]
fn hello_example_prints_greeting() {
    let output = run_file(&examples_dir().join("hello.fire"));

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "hello from axol\n");
}

#[test]
fn import_example_prints_greeting() {
    let output = run_file(&examples_dir().join("import").join("main.fire"));

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "hello, axol!\n");
}

// ---------------------------------------------------------------- run modes

#[test]
fn script_mode_runs_statements() {
    let dir = temp_dir("script");
    let file = write_file(
        &dir,
        "script.fire",
        "import(\"io\") as io;\nio:println(1 + 2);\n",
    );
    let file = file.to_string_lossy().into_owned();

    for flag in ["--script", "-s"] {
        let output = run_axol(&["run", flag, &file], &dir);

        assert_clean_success(&output);
        assert_eq!(stdout(&output), "3\n");
    }

    let output = run_axol(&["run", &file], &dir);

    assert_failure(&output);
    assert_stderr_contains(&output, "program mode only accepts declarations");
}

#[test]
fn program_without_main_fails() {
    let dir = temp_dir("no-main");
    let file = write_file(&dir, "no_main.fire", "func helper() { return 1; }\n");

    let output = run_file(&file);

    assert_failure(&output);
    assert_stderr_contains(&output, "name not found: 'main'");
}

#[test]
fn run_without_file_fails() {
    let output = run_axol(&["run"], &manifest_dir());

    assert_failure(&output);
    assert_stderr_contains(&output, "missing file");
}

#[test]
fn run_missing_file_fails() {
    let dir = temp_dir("missing-file");
    let output = run_axol(&["run", "nope.fire"], &dir);

    assert_failure(&output);
    assert_stderr_contains(&output, "nope.fire");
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

#[test]
fn local_import_is_relative_to_the_importing_file() {
    let dir = temp_dir("import-relative");
    write_file(
        &dir,
        "app/main.fire",
        r#"import("io") as io;
import("./lib/a.fire") as a;

func main() {
    io:println(a:name());
}
"#,
    );
    write_file(
        &dir,
        "app/lib/a.fire",
        "import(\"./b.fire\") as b;\nfunc name() { return \"a>\" .. b:name(); }\n",
    );
    write_file(
        &dir,
        "app/lib/b.fire",
        "import(\"../../shared/c.fire\") as c;\nfunc name() { return \"b>\" .. c:name(); }\n",
    );
    write_file(&dir, "shared/c.fire", "func name() { return \"c\"; }\n");

    // The cwd is not the entry's directory: imports must not depend on it.
    let cwd = temp_dir("import-relative-cwd");
    let entry = dir.join("app/main.fire").to_string_lossy().into_owned();
    let output = run_axol(&["run", &entry], &cwd);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "a>b>c\n");
}

#[test]
fn module_imported_twice_is_loaded_once() {
    let dir = temp_dir("import-cache");
    write_file(
        &dir,
        "main.fire",
        r#"import("io") as io;
import("./first.fire") as first;
import("./second.fire") as second;

func main() {
    first:bump();
    first:bump();
    io:println(second:count());
}
"#,
    );
    write_file(
        &dir,
        "counter.fire",
        r#"import("io") as io;

var count = 0;
var loaded = load();

func load() {
    io:println("counter loaded");
    return true;
}

func bump() { count += 1; }
func get() { return count; }
"#,
    );
    write_file(
        &dir,
        "first.fire",
        "import(\"./counter.fire\") as counter;\nfunc bump() { counter:bump(); }\n",
    );
    write_file(
        &dir,
        "second.fire",
        "import(\"./counter.fire\") as counter;\nfunc count() { return counter:get(); }\n",
    );

    let output = run_file(&dir.join("main.fire"));

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "counter loaded\n2\n");
}

#[test]
fn cyclic_import_terminates() {
    let dir = temp_dir("import-cycle");
    write_file(
        &dir,
        "main.fire",
        "import(\"io\") as io;\nimport(\"./a.fire\") as a;\nfunc main() { io:println(a:name()); }\n",
    );
    write_file(
        &dir,
        "a.fire",
        "import(\"./b.fire\") as b;\nfunc name() { return \"a\"; }\n",
    );
    write_file(
        &dir,
        "b.fire",
        "import(\"./a.fire\") as a;\nfunc name() { return \"b\"; }\n",
    );

    let output = run_file(&dir.join("main.fire"));

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "a\n");
}

#[test]
fn unknown_module_fails() {
    let dir = temp_dir("import-unknown");
    let file = write_file(
        &dir,
        "main.fire",
        "import(\"nope\") as n;\nfunc main() {}\n",
    );

    let output = run_file(&file);

    assert_failure(&output);
    assert_stderr_contains(&output, "module 'nope' not found");
}

#[test]
fn missing_local_module_fails() {
    let dir = temp_dir("import-missing");
    let file = write_file(
        &dir,
        "main.fire",
        "import(\"./missing.fire\") as m;\nfunc main() {}\n",
    );

    let output = run_file(&file);

    assert_failure(&output);
    assert_stderr_contains(&output, "local module");
    assert_stderr_contains(&output, "missing.fire");
}

#[test]
fn import_requires_a_string() {
    let dir = temp_dir("import-not-string");
    let file = write_file(&dir, "main.fire", "import(1) as m;\nfunc main() {}\n");

    let output = run_file(&file);

    assert_failure(&output);
    assert_stderr_contains(&output, "import() expected a string path");
}

#[test]
fn error_in_imported_module_points_to_that_module() {
    let dir = temp_dir("import-error");
    write_file(
        &dir,
        "main.fire",
        "import(\"./broken.fire\") as broken;\nfunc main() { broken:fail(); }\n",
    );
    write_file(
        &dir,
        "broken.fire",
        "type P { var x: int; }\n\nfunc fail() {\n    var p = P:{x = 1};\n    return p.missing;\n}\n",
    );

    let output = run_file(&dir.join("main.fire"));

    assert_failure(&output);
    assert_stderr_contains(&output, "broken.fire, line 5");
    assert_stderr_contains(&output, "attribute not found: 'missing'");
}

// ---------------------------------------------------------------- errors

#[test]
fn runtime_error_points_to_file_and_line() {
    let dir = temp_dir("error-position");
    let file = write_file(
        &dir,
        "bad.fire",
        "type P { var y: int; }\n\nfunc main() {\n    var p = P:{y = 1};\n    return p.x;\n}\n",
    );

    let output = run_file(&file);

    assert_failure(&output);
    assert_stderr_contains(&output, "bad.fire");
    assert_stderr_contains(&output, "line 5");
    assert_stderr_contains(&output, "attribute not found: 'x'");
    assert!(
        !stderr(&output).contains("'#") && !stderr(&output).contains(": #"),
        "name was not resolved:\n{}",
        stderr(&output)
    );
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
    assert_stdout_contains(&output, "run --script <file>");
}
