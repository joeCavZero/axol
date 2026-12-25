mod common;

use common::*;

#[test]
fn arguments_after_the_file_reach_the_program() {
    let source = program(&["io", "os"], "io:println(os:args());");
    let output = run_source_with("os_args", &source, &["x", "-s", "y"], &[]);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "[\"x\", \"-s\", \"y\"]\n");
}

#[test]
fn arguments_after_the_double_dash_reach_a_project() {
    let root = write_project(
        "os_args_project",
        &[(
            "src/main.fire",
            "import(\"io\") as io;\nimport(\"os\") as os;\nfunc main() { io:println(os:args()); }\n",
        )],
    );

    let output = run_project_in(&root, &["--", "a", "--b"]);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "[\"a\", \"--b\"]\n");

    let output = run_project_in(&root, &[]);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "[]\n");
}

#[test]
fn no_arguments_is_an_empty_vec() {
    let out = run_ok(
        "os_no_args",
        &program(&["io", "os"], "io:println(os:args());"),
    );

    assert_eq!(out, "[]\n");
}

#[test]
fn env_reads_set_and_missing_variables() {
    let source = program(
        &["io", "os"],
        r#"
        io:println(os:env("AXOL_TEST_VAR"), os:env("AXOL_TEST_MISSING"));
        io:println(os:envs()["AXOL_TEST_VAR"]);
        "#,
    );
    let output = run_source_with("os_env", &source, &[], &[("AXOL_TEST_VAR", "ação")]);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "ação nil\nação\n");
}

#[cfg(unix)]
#[test]
fn set_env_is_seen_by_children() {
    let out = run_ok(
        "os_set_env",
        &program(
            &["io", "os", "process"],
            r#"
            os:set_env("AXOL_CHILD_VAR", "from parent");
            io:print(process:run("sh", ["-c", "echo $AXOL_CHILD_VAR"]).stdout);
            os:remove_env("AXOL_CHILD_VAR");
            io:print("[" .. process:run("sh", ["-c", "echo $AXOL_CHILD_VAR"]).stdout);
            io:println(os:env("AXOL_CHILD_VAR"));
            "#,
        ),
    );

    assert_eq!(out, "from parent\n[\nnil\n");
}

#[test]
fn invalid_env_name_is_an_error() {
    let err = run_err(
        "os_set_env_bad",
        &program(&["os"], r#"os:set_env("A=B", "x");"#),
    );

    assert!(
        err.contains("os:set_env() got an invalid variable name \"A=B\""),
        "{err}"
    );
}

#[test]
fn current_dir_changes() {
    let dir = temp_dir("os_cwd_target");
    let canonical = axol::project::canonicalize(&dir).unwrap();
    let target = canonical.to_string_lossy().into_owned();

    let source = program(
        &["io", "os"],
        &format!(
            r#"
            os:set_current_dir({target:?});
            io:println(os:current_dir());
            "#
        ),
    );

    assert_eq!(run_ok("os_cwd", &source), format!("{target}\n"));

    let err = run_err(
        "os_cwd_missing",
        &program(&["os"], r#"os:set_current_dir("/definitely/not/here");"#),
    );
    assert!(
        err.contains("os:set_current_dir() failed to change to '/definitely/not/here'"),
        "{err}"
    );
}

#[test]
fn platform() {
    let out = run_ok(
        "os_platform",
        &program(
            &["io", "os"],
            r#"
            io:println(os:name(), os:family(), os:arch());
            io:println(os:temp_dir() != "", os:cpu_count() >= 1);
            "#,
        ),
    );

    assert_eq!(
        out,
        format!(
            "{} {} {}\ntrue true\n",
            std::env::consts::OS,
            std::env::consts::FAMILY,
            std::env::consts::ARCH
        )
    );
}

#[cfg(unix)]
#[test]
fn home_dir_reads_home() {
    let source = program(&["io", "os"], "io:println(os:home_dir());");
    let output = run_source_with("os_home", &source, &[], &[("HOME", "/home/fire")]);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "/home/fire\n");
}
