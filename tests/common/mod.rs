//! Helpers shared by the integration tests: they run the `axol` binary
//! (with `NO_COLOR=1`) on temporary `.fire` files.
// Each test crate uses a different subset of these helpers.
#![allow(dead_code)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn axol_bin() -> &'static str {
    env!("CARGO_BIN_EXE_axol")
}

pub fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn examples_dir() -> PathBuf {
    manifest_dir().join("examples")
}

/// Every `.fire` file under `dir`, recursively, sorted.
pub fn fire_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();

    for entry in fs::read_dir(dir).expect("failed to read directory") {
        let path = entry.expect("failed to read directory entry").path();

        if path.is_dir() {
            files.extend(fire_files(&path));
        } else if path
            .extension()
            .is_some_and(|extension| extension == "fire")
        {
            files.push(path);
        }
    }

    files.sort();
    files
}

pub fn run_axol(args: &[&str], cwd: &Path) -> Output {
    run_axol_with_stdin(args, cwd, "")
}

pub fn run_axol_with_stdin(args: &[&str], cwd: &Path, stdin: &str) -> Output {
    let mut child = Command::new(axol_bin())
        .args(args)
        .current_dir(cwd)
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to run axol");

    child
        .stdin
        .take()
        .expect("child has no stdin")
        .write_all(stdin.as_bytes())
        .expect("failed to write child stdin");

    child.wait_with_output().expect("failed to wait for axol")
}

pub fn run_file(path: &Path) -> Output {
    let path = path.to_string_lossy().into_owned();

    run_axol(&["run", &path], &manifest_dir())
}

pub fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

pub fn assert_clean_success(output: &Output) {
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "process failed\nstatus: {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        stdout(output),
        stderr(output)
    );
}

pub fn assert_failure(output: &Output) {
    assert_eq!(
        output.status.code(),
        Some(1),
        "expected exit code 1\nstdout:\n{}\nstderr:\n{}",
        stdout(output),
        stderr(output)
    );
}

pub fn assert_stdout_contains(output: &Output, expected: &str) {
    assert!(
        stdout(output).contains(expected),
        "stdout did not contain {expected:?}\nstdout:\n{}\nstderr:\n{}",
        stdout(output),
        stderr(output)
    );
}

pub fn assert_stderr_contains(output: &Output, expected: &str) {
    assert!(
        stderr(output).contains(expected),
        "stderr did not contain {expected:?}\nstderr:\n{}\nstdout:\n{}",
        stderr(output),
        stdout(output)
    );
}

pub fn temp_dir(name: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is before unix epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("axol-test-{name}-{nonce}"));

    fs::create_dir_all(&path).expect("failed to create temp test directory");

    path
}

pub fn write_file(dir: &Path, name: &str, source: &str) -> PathBuf {
    let path = dir.join(name);

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("failed to create parent directory");
    }

    fs::write(&path, source).expect("failed to write test file");

    path
}

/// Writes `source` to a new temporary `<name>.fire` and runs it in program mode.
pub fn run_source(name: &str, source: &str) -> Output {
    let dir = temp_dir(name);
    let file = write_file(&dir, &format!("{name}.fire"), source);

    run_file(&file)
}

/// Writes `source` to a new temporary `<name>.fire` and runs it in script mode.
pub fn run_script_source(name: &str, source: &str) -> Output {
    let dir = temp_dir(name);
    let file = write_file(&dir, &format!("{name}.fire"), source);
    let file = file.to_string_lossy().into_owned();

    run_axol(&["run", "--script", &file], &dir)
}
