//! Threads are green threads: these tests never depend on how the scheduler
//! interleaves them, only on results and states.

mod common;

use std::time::{Duration, Instant};

use axol::execute::{AxolRunOptions, AxolTarget, execute_with_env};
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
fn join_waits_and_returns_the_value() {
    assert_program_prints(
        "threads-join",
        &format!(
            "{WAIT}\nfunc slow() {{ threads:sleep(20); return 7; }}\nfunc fast() {{ return 1; }}\nfunc nothing() {{}}"
        ),
        r#"var done = threads:spawn(fast);
wait(done);
io:println(done.join());
var pending = threads:spawn(slow);
io:println(pending.join(), pending.get(), pending.state());
io:println(pending.join());
io:println(try threads:spawn(slow).join() else 0);
io:println(threads:spawn(nothing).join());"#,
        "1\n7 7 finished\n7\n7\nnil\n",
    );
}

const BAD: &str = "func bad() { threads:sleep(10); throw(\"broken\"); }";

#[test]
fn join_raises_the_error_of_a_thread_that_was_still_running() {
    assert_program_fails(
        "threads-join-fails",
        BAD,
        "threads:spawn(bad).join();\nio:println(\"not here\");",
        "error: broken\n",
    );

    assert_program_prints(
        "threads-join-try",
        BAD,
        r#"var t = threads:spawn(bad);
io:println(t.is_finished(), try t.join() else 0, t.state());
io:println(try t.join());"#,
        "false 0 failed\nnil\n",
    );
}

#[test]
fn a_failed_thread_does_not_affect_the_others() {
    assert_program_prints(
        "threads-independent",
        &format!("{BAD}\nfunc good() {{ threads:sleep(30); return 5; }}"),
        "var b = threads:spawn(bad);\nvar g = threads:spawn(good);\nio:println(g.join(), b.state());",
        "5 failed\n",
    );
}

#[test]
fn join_several_threads_in_sequence() {
    assert_program_prints(
        "threads-join-sequence",
        "func work(n, ms) { threads:sleep(ms); if n == 2 { throw(\"two\"); } return n * 10; }",
        r#"var all = [];
// The first ones end last.
for (var i = 0; i < 5; i += 1) { all.push(threads:spawn(work, i, 25 - i * 5)); }
var total = 0;
for (var i = 0; i < 5; i += 1) { total += try all[i].join() else 1; }
io:println(total);"#,
        "81\n",
    );
}

#[test]
fn a_thread_can_join_another() {
    let declarations = format!(
        "{BAD}\nfunc slow() {{ threads:sleep(10); return 1; }}\nfunc add(t) {{ return t.join() + 1; }}"
    );

    assert_program_prints(
        "threads-join-chain",
        &declarations,
        r#"var a = threads:spawn(slow);
var b = threads:spawn(add, a);
var c = threads:spawn(add, b);
var other = threads:spawn(add, a);
io:println(c.join(), other.join());"#,
        "3 2\n",
    );
    assert_program_fails(
        "threads-join-chain-fails",
        &declarations,
        "threads:spawn(add, threads:spawn(add, threads:spawn(bad))).join();",
        "error: broken\n",
    );
}

#[test]
fn join_a_cancelled_thread_is_nil() {
    assert_program_prints(
        "threads-join-cancelled",
        "func slow() { threads:sleep(5000); return 1; }\nfunc stop(t) { threads:sleep(10); t.cancel(); }",
        r#"var before = threads:spawn(slow);
before.cancel();
io:println(before.join());
// Cancelled while main waits.
var during = threads:spawn(slow);
threads:spawn(stop, during);
io:println(during.join(), try during.join() else "no error");"#,
        "nil\nnil nil\n",
    );
}

#[test]
fn a_waiting_thread_can_be_paused_and_resumed() {
    assert_program_prints(
        "threads-join-paused",
        "func slow() { threads:sleep(10); return 1; }\nfunc add(t) { return t.join() + 1; }",
        r#"var t = threads:spawn(add, threads:spawn(slow));
threads:sleep(2);
t.pause();
t.resume();
io:println(t.join());"#,
        "2\n",
    );
}

#[test]
fn join_where_it_can_not_wait_is_an_error() {
    const OWN: &str = "var me = nil;\nfunc own() { return me.join(); }";

    assert_program_fails(
        "threads-join-itself",
        OWN,
        "me = threads:spawn(own);\nme.join();",
        "error: join() called by a thread on itself: it would wait forever\n",
    );
    assert_program_prints(
        "threads-join-itself-try",
        "var me = nil;\nfunc own() { return try me.join() else 3; }",
        "me = threads:spawn(own);\nio:println(me.join());",
        "3\n",
    );

    let declarations =
        "func slow() { threads:sleep(10); return 4; }\nfunc wait_for(t) { return t.join(); }";

    assert_program_fails(
        "threads-join-callback",
        declarations,
        "[threads:spawn(slow)].transform(wait_for);",
        "error: join() can't wait inside a function called by a method, such as v.transform(f)",
    );
    // It has nothing to wait for once the thread is done, and the failure
    // does not disturb the thread that called it.
    assert_program_prints(
        "threads-join-callback-done",
        declarations,
        r#"var t = threads:spawn(slow);
io:println(try [t].transform(wait_for) else "error");
io:println(t.join());
io:println([t].transform(wait_for));"#,
        "error\n4\n[4]\n",
    );
}

/// Fire only schedules a module's threads while its initializers run.
#[test]
fn join_a_thread_started_by_an_imported_module() {
    let out = project_ok(
        "threads-join-module",
        &[
            (
                "src/m.fire",
                "import(\"threads\") as _t;\nfunc slow() { _t:sleep(5); return 3; }\nfunc _add(t) { return t.join() + 1; }\nvar inside = _t:spawn(slow).join();\nvar first = _t:spawn(slow);\nvar second = _t:spawn(_add, first);\n",
            ),
            (
                "src/main.fire",
                "import(\"io\") as io;\nimport(\"/m\") as m;\nfunc main() { io:println(m:inside, m:second.join(), m:first.join()); }\n",
            ),
        ],
    );

    assert_eq!(out, "3 4 3\n");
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
        "threads-sleep-none",
        "",
        "threads:sleep();",
        "threads:sleep() expected 1 argument, got 0",
    );
    assert_program_fails(
        "threads-sleep-two",
        "",
        "threads:sleep(1, 2);",
        "threads:sleep() expected 1 argument, got 2",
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
        "var t = threads:spawn(bad);\nt.join();",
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
        "[1].pause();",
        "pause() is not supported for vec",
    );
    assert_program_fails(
        "threads-recv-str",
        "",
        "\"s\".state();",
        "state() is not supported for string",
    );
    assert_program_fails(
        "threads-recv-obj",
        "type T { var x: int; }",
        "T:{x = 1}.pause();",
        "pause() is not supported for object",
    );
    assert_program_fails(
        "threads-spawn-int",
        "",
        "threads:spawn(1);",
        "threads:spawn() expected a function",
    );
}

#[test]
fn methods_refuse_arguments_they_do_not_take() {
    let mut body = String::from("var t = threads:spawn(f);\nwait(t);\n");

    for method in ["join", "state", "is_finished", "pause", "resume", "cancel"] {
        body.push_str(&format!(
            "io:println(try t.{method}(1) else \"refused\");\n"
        ));
    }

    body.push_str("io:println(try t.get(1, 2) else \"refused\");\nio:println(t.get(1));");

    assert_program_prints(
        "threads-method-args",
        &format!("{WAIT}\nfunc f() {{ return 5; }}"),
        &body,
        &format!("{}5\n", "refused\n".repeat(7)),
    );

    for (name, call, expected) in [
        ("threads-join-arg", "join(1)", "join() takes no arguments"),
        (
            "threads-get-args",
            "get(1, 2)",
            "get() expected 0 to 1 arguments, got 2",
        ),
    ] {
        assert_program_fails(
            name,
            "func f() {}",
            &format!("threads:spawn(f).{call};"),
            expected,
        );
    }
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
        total += t.join();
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

    let result = execute_with_env(
        fire,
        &AxolTarget::File(file.clone()),
        &AxolRunOptions::default(),
    );

    assert!(result.is_ok(), "{}", result.unwrap_err());
}
