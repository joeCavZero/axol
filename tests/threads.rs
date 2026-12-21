//! Threads are green threads: these tests never depend on how the scheduler
//! interleaves them, only on results and states.

mod common;

use std::time::{Duration, Instant};

use axol::execute::{AxolRunMode, AxolRunOptions, execute_file_with_env};
use fire::prelude::*;

use common::*;

const PRELUDE: &str = "import(\"io\") as io;\nimport(\"threads\") as threads;\n";

fn program(declarations: &str, body: &str) -> String {
    format!("{PRELUDE}{declarations}\nfunc main() {{\n{body}\n}}\n")
}

fn assert_program_prints(name: &str, declarations: &str, body: &str, expected: &str) {
    let source = program(declarations, body);
    let output = run_source(name, &source);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), expected, "source:\n{source}");
}

fn assert_program_fails(name: &str, declarations: &str, body: &str, expected: &str) {
    let source = program(declarations, body);
    let output = run_source(name, &source);

    assert_failure(&output);
    assert_stderr_contains(&output, expected);
}

/// Polls until `t` is done.
const WAIT: &str = "func wait(t) { while !t.is_finished() { threads:yield(); } }";

#[test]
fn spawn_runs_the_function_with_its_arguments() {
    assert_program_prints(
        "threads-spawn",
        &format!("{WAIT}\nfunc add(a, b, c) {{ return a + b + c; }}"),
        "var t = threads:spawn(add, 1, 2, 3);\nwait(t);\nio:println(t.get(), t.state());",
        "6 finished\n",
    );
}

#[test]
fn spawn_accepts_native_functions() {
    assert_program_prints(
        "threads-native",
        WAIT,
        "var t = threads:spawn(io:println, \"from\", \"native\");\nwait(t);\nio:println(t.state());",
        "from native\nfinished\n",
    );
}

#[test]
fn join_returns_the_value_or_waits() {
    assert_program_prints(
        "threads-join",
        &format!(
            "{WAIT}\nfunc slow() {{ threads:sleep(20); return 7; }}\nfunc fast() {{ return 1; }}"
        ),
        r#"var done = threads:spawn(fast);
wait(done);
io:println(done.join());
var pending = threads:spawn(slow);
var joined = pending.join();
io:println(joined, pending.get(), pending.state());"#,
        "1\nnil 7 finished\n",
    );
}

#[test]
fn sleep_waits_at_least_the_requested_time() {
    let source = program("", "threads:sleep(40);\nio:println(\"awake\");");
    let start = Instant::now();
    let output = run_source("threads-sleep", &source);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "awake\n");
    assert!(start.elapsed() >= Duration::from_millis(40));

    assert_program_fails(
        "threads-sleep-negative",
        "",
        "threads:sleep(-1);",
        "threads:sleep() expected non-negative milliseconds",
    );
    assert_program_fails(
        "threads-sleep-string",
        "",
        "threads:sleep(\"a\");",
        "threads:sleep() expected int milliseconds",
    );
    assert_program_fails(
        "threads-yield-args",
        "",
        "threads:yield(1);",
        "threads:yield() takes no arguments",
    );
}

const COUNTER: &str = r#"
var count = 0;

func count_forever() {
    while true {
        count += 1;
        threads:yield();
    }
}

func spin(n) {
    var i = 0;
    while i < n { threads:yield(); i += 1; }
}
"#;

#[test]
fn pause_stops_progress_and_resume_continues() {
    assert_program_prints(
        "threads-pause",
        COUNTER,
        r#"var t = threads:spawn(count_forever);
while count == 0 { threads:yield(); }
t.pause();
var paused_at = count;
spin(20);
io:println(t.state(), count == paused_at);
t.resume();
spin(20);
io:println(t.state(), count > paused_at);
t.cancel();"#,
        "paused true\nrunning true\n",
    );
}

#[test]
fn cancel_stops_the_thread_for_good() {
    assert_program_prints(
        "threads-cancel",
        COUNTER,
        r#"var t = threads:spawn(count_forever);
while count == 0 { threads:yield(); }
t.cancel();
var cancelled_at = count;
spin(20);
t.resume();
spin(20);
io:println(t.state(), count == cancelled_at, t.is_finished(), t.get(), t.join());"#,
        "cancelled true true nil nil\n",
    );
}

#[test]
fn failed_thread_reports_its_error_on_get() {
    let declarations = format!("{WAIT}\nfunc bad() {{ return 1 / 0; }}");

    let source = program(
        &declarations,
        "var t = threads:spawn(bad);\nwait(t);\nio:println(t.state());\nio:println(\"before get\");\nt.get();",
    );
    let output = run_source("threads-failed-get", &source);

    assert_failure(&output);
    assert_eq!(stdout(&output), "failed\nbefore get\n");
    assert_stderr_contains(&output, "division by zero");

    assert_program_fails(
        "threads-failed-join",
        &declarations,
        "var t = threads:spawn(bad);\nt.join();\nt.join();",
        "division by zero",
    );
}

#[test]
fn get_returns_the_default_while_pending() {
    assert_program_prints(
        "threads-get-default",
        "func slow() { threads:sleep(30); return 1; }",
        "var t = threads:spawn(slow);\nio:println(t.get(42), t.get());\nt.join();\nio:println(t.get(42));",
        "42 nil\n1\n",
    );
}

#[test]
fn methods_require_a_thread() {
    assert_program_fails(
        "threads-recv-vec",
        "",
        "[1].join();",
        "join() expected a thread",
    );
    assert_program_fails(
        "threads-recv-str",
        "",
        "\"s\".state();",
        "state() expected a thread",
    );
    assert_program_fails(
        "threads-recv-obj",
        "type T { var x: int; }",
        "T:{x = 1}.pause();",
        "pause() expected a thread",
    );
    assert_program_fails(
        "threads-spawn-int",
        "",
        "threads:spawn(1);",
        "threads:spawn() expected a function",
    );
}

#[test]
fn state_changes_work_on_const_threads() {
    assert_program_prints(
        "threads-const",
        COUNTER,
        r#"const t = threads:spawn(count_forever);
t.pause();
io:println(t.state());
t.resume();
t.cancel();
io:println(t.state());"#,
        "paused\ncancelled\n",
    );
}

#[test]
fn running_threads_are_abandoned_when_main_returns() {
    let start = Instant::now();

    assert_program_prints(
        "threads-abandoned",
        COUNTER,
        "threads:spawn(count_forever);\nspin(5);\nio:println(\"main done\");",
        "main done\n",
    );

    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn threads_work_in_script_mode() {
    let output = run_script_source(
        "threads-script",
        &format!(
            "{PRELUDE}func double(x) {{ return x * 2; }}\nvar t = threads:spawn(double, 21);\nt.join();\nio:println(t.get());\n"
        ),
    );

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "42\n");
}

const MANY: &str = r#"
func work(n) {
    var parts = [];
    var i = 0;
    while i < 20 {
        parts = [parts, [i, n]];
        threads:yield();
        i += 1;
    }
    return n * 2;
}

func main() {
    var all = [];
    var i = 0;
    while i < 200 {
        all = [all, threads:spawn(work, i)];
        i += 1;
    }

    var total = 0;
    while i > 0 {
        i -= 1;
        var t = all[1];
        all = all[0];
        t.join();
        total += t.get();
    }

    // 2 * (0 + 1 + ... + 199)
    if total != 39800 {
        var wrong = 1 / 0;
    }
}
"#;

#[test]
fn many_threads_finish_with_the_garbage_collector_running() {
    let dir = temp_dir("threads-many-cli");
    let file = write_file(&dir, "many.fire", &format!("{PRELUDE}{MANY}"));

    // Through the CLI, with the default collector interval.
    assert_clean_success(&run_file(&file));

    // With the collector running every millisecond, while threads build garbage.
    let mut fire = FireEnv::new();
    fire.set_garbage_collector_interval(Duration::from_millis(1));

    let result = execute_file_with_env(
        fire,
        &file.to_string_lossy(),
        AxolRunMode::Program,
        &AxolRunOptions::default(),
    );

    assert!(result.is_ok(), "{}", result.unwrap_err());
}
