#![cfg(unix)]

mod common;

use common::*;

fn process_ok(name: &str, body: &str) -> String {
    run_ok(name, &program(&["io", "process"], body))
}

fn process_err(name: &str, body: &str) -> String {
    run_err(name, &program(&["io", "process"], body))
}

#[test]
fn run_collects_code_and_output() {
    let out = process_ok(
        "process_run",
        r#"
        const out = process:run("sh", ["-c", "echo out; echo err >&2; exit 3"]);
        io:println(out.code, out.success, out is process:Output);
        io:print(out.stdout, out.stderr);
        "#,
    );

    assert_eq!(out, "3 false true\nout\n err\n");
}

#[test]
fn run_options() {
    let dir = temp_dir("process_cwd_target");
    let target = axol::project::canonicalize(&dir)
        .unwrap()
        .to_string_lossy()
        .into_owned();

    let out = process_ok(
        "process_options",
        &format!(
            r#"
            io:print(process:run("pwd", [], {{"cwd" = {target:?}}}).stdout);
            io:print(process:run("sh", ["-c", "echo $AXOL_A-$AXOL_B"], {{"env" = {{"AXOL_A" = "1", "AXOL_B" = "2"}}}}).stdout);
            io:print(process:run("cat", [], {{"stdin" = "fed\nin\n"}}).stdout);
            io:print("[" .. process:run("sh", ["-c", "echo $HOME"], {{"clear_env" = true}}).stdout);
            "#
        ),
    );

    assert_eq!(out, format!("{target}\n1-2\nfed\nin\n[\n"));
}

#[test]
fn non_zero_exit_is_not_an_error() {
    let out = process_ok(
        "process_false",
        r#"
        const out = process:run("false", []);
        io:println(out.code, out.success);
        "#,
    );

    assert_eq!(out, "1 false\n");
}

#[test]
fn missing_command_is_an_error() {
    let err = process_err(
        "process_missing",
        r#"process:run("axol-no-such-command", []);"#,
    );

    assert!(
        err.contains(
            "process:run() failed to start 'axol-no-such-command': No such file or directory"
        ),
        "{err}"
    );
}

#[test]
fn unknown_option_is_an_error() {
    let err = process_err(
        "process_bad_option",
        r#"process:run("true", [], {"cdw" = "/"});"#,
    );

    assert!(
        err.contains("process:run() got an unknown option \"cdw\""),
        "{err}"
    );
}

#[test]
fn spawn_write_wait() {
    let out = process_ok(
        "process_spawn_cat",
        r#"
        const cat = process:spawn("cat", [], {"stdin" = "pipe"});
        io:println(cat is process:Child, cat.pid() > 0);
        cat.write("one\n");
        cat.write("two\n");
        cat.close_stdin();
        const out = cat.wait();
        io:print(out.stdout);
        io:println(out.code, out.success);
        "#,
    );

    assert_eq!(out, "true true\none\ntwo\n0 true\n");
}

#[test]
fn try_wait_does_not_block() {
    let out = process_ok(
        "process_try_wait",
        r#"
        const child = process:spawn("sleep", ["5"]);
        io:println(child.try_wait());
        child.kill();
        const out = child.wait();
        io:println(out.code, out.success);
        "#,
    );

    assert_eq!(out, "nil\nnil false\n");
}

#[test]
fn try_wait_returns_output_once_exited() {
    let out = process_ok(
        "process_try_wait_done",
        r#"
        const child = process:spawn("sh", ["-c", "exit 4"]);
        var result = child.try_wait();

        while result == nil {
            result = child.try_wait();
        }

        io:println(result.code, result.success, "[" .. result.stdout .. "]");
        child.close();
        "#,
    );

    assert_eq!(out, "4 false []\n");
}

#[test]
fn use_after_close_is_an_error() {
    let err = process_err(
        "process_closed",
        r#"
        const child = process:spawn("true", []);
        child.close();
        child.close();
        child.pid();
        "#,
    );

    assert!(
        err.contains("process:Child.pid() called on a closed child process"),
        "{err}"
    );

    let err = process_err(
        "process_after_wait",
        r#"
        const child = process:spawn("true", []);
        child.wait();
        child.wait();
        "#,
    );

    assert!(
        err.contains("process:Child.wait() called on a closed child process"),
        "{err}"
    );
}

#[test]
fn write_needs_a_piped_stdin() {
    let err = process_err(
        "process_write_null",
        r#"
        const child = process:spawn("cat", []);
        child.write("x");
        "#,
    );

    assert!(
        err.contains("process:Child.write() needs stdin as \"pipe\""),
        "{err}"
    );
}

#[test]
fn exit_code() {
    let output = run_source(
        "process_exit",
        &program(
            &["io", "process"],
            r#"
            io:print("before");
            process:exit(3);
            io:println("after");
            "#,
        ),
    );

    assert_eq!(output.status.code(), Some(3));
    assert_eq!(stdout(&output), "before");
}

#[test]
fn pid_matches_the_process() {
    let output = run_source(
        "process_pid",
        &program(&["io", "process"], "io:println(process:pid());"),
    );

    assert_clean_success(&output);
    let pid: u32 = stdout(&output).trim().parse().unwrap();
    assert!(pid > 0);
}
