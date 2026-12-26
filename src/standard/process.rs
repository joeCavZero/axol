//! The `process` module: this process (`pid`, `exit`) and child processes.
//!
//! There is no implicit shell: the command and its arguments are passed to
//! the program as they are. To use a shell, run it explicitly:
//! `process:run("sh", ["-c", "echo $HOME"])`.
//!
//! Output of a child is decoded as UTF-8 with invalid bytes replaced by
//! U+FFFD.
//!
//! Waiting for a child (`run`, `Child.wait`) blocks every Fire thread; poll
//! with `Child.try_wait()` and `threads:yield()` to keep them running.

use std::io::{self, Write};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};

use fire::prelude::*;

use crate::standard::ffi;
use crate::standard::utils::*;

const OUTPUT_FIELDS: [&str; 4] = ["code", "success", "stdout", "stderr"];

const RUN_OPTIONS: [&str; 4] = ["cwd", "env", "clear_env", "stdin"];
const SPAWN_OPTIONS: [&str; 6] = ["cwd", "env", "clear_env", "stdin", "stdout", "stderr"];

thread_local! {
    static CHILDREN: AxolHandles<Child> = AxolHandles::new("child process");
}

#[derive(Clone, Copy)]
struct Types {
    output: FireHeapPtr,
    child: FireHeapPtr,
}

/// With `in_test`, `process:exit` is an error: it would end the other tests
/// too.
pub fn setup(fire: &mut FireEnv, in_test: bool) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let types = Types {
        output: new_type(fire, &mut module, "Output", &OUTPUT_FIELDS),
        child: new_type(fire, &mut module, "Child", &[ID_FIELD]),
    };

    let exit: AxolNativeFunction = if in_test { exit_in_test } else { exit };
    let functions: [(&str, AxolNativeFunction); 2] = [("pid", pid), ("exit", exit)];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match module.register_immutable_native_function(fire, "run", move |ctx| run(ctx, types)) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match module.register_immutable_native_function(fire, "spawn", move |ctx| spawn(ctx, types)) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    add_method(fire, types.child, "pid", move |ctx| child_pid(ctx, types));
    add_method(fire, types.child, "write", move |ctx| {
        child_write(ctx, types)
    });
    add_method(fire, types.child, "close_stdin", move |ctx| {
        child_close_stdin(ctx, types)
    });
    add_method(fire, types.child, "try_wait", move |ctx| {
        child_try_wait(ctx, types)
    });
    add_method(fire, types.child, "wait", move |ctx| child_wait(ctx, types));
    add_method(fire, types.child, "kill", move |ctx| child_kill(ctx, types));
    add_method(fire, types.child, "close", move |ctx| {
        child_close(ctx, types)
    });

    Ok(module)
}

// ======================
// This process
// ======================

/// `process:pid()`.
fn pid(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "process:pid") {
        Ok(()) => Ok(int_cell(std::process::id() as isize)),
        Err(e) => Err(e),
    }
}

/// `process:exit(code)`: flushes stdout and stderr and ends the process.
fn exit(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "process:exit";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let code = match arg_int(ctx, name, 0) {
        Ok(code) => code,
        Err(e) => return Err(e),
    };

    let code = match i32::try_from(code) {
        Ok(code) => code,
        Err(_) => {
            return Err(fail(format!(
                "{name}() code {code} does not fit in 32 bits"
            )));
        }
    };

    let _ = io::stdout().flush();
    let _ = io::stderr().flush();

    // `exit` runs the destructors of this thread.
    ffi::forget_libraries();

    std::process::exit(code)
}

/// `process:exit(code)` under `axol test`.
fn exit_in_test(_: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    Err(fail("process:exit() can't be called in a test"))
}

// ======================
// Starting children
// ======================

/// Where a child's standard stream goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamMode {
    Inherit,
    Pipe,
    Null,
}

impl StreamMode {
    fn stdio(self) -> Stdio {
        match self {
            Self::Inherit => Stdio::inherit(),
            Self::Pipe => Stdio::piped(),
            Self::Null => Stdio::null(),
        }
    }
}

fn stream_mode(
    ctx: &FireNativeFunctionCallContext,
    options: &AxolOptions,
    name: &str,
    key: &str,
    default: StreamMode,
) -> Result<StreamMode, FireError> {
    match options.string(ctx, key) {
        Ok(None) => Ok(default),
        Ok(Some(mode)) => match mode.as_str() {
            "inherit" => Ok(StreamMode::Inherit),
            "pipe" => Ok(StreamMode::Pipe),
            "null" => Ok(StreamMode::Null),

            _ => Err(fail(format!(
                "{name}() option {key:?} must be \"inherit\", \"pipe\" or \"null\", got {mode:?}"
            ))),
        },
        Err(e) => Err(e),
    }
}

/// The command from `cmd`, `args` and the shared options (`cwd`, `env`,
/// `clear_env`).
fn build_command(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    allowed_options: &[&str],
) -> Result<(Command, String, AxolOptions), FireError> {
    match expect_args_range(ctx, name, 2, 3) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let program = match arg_string(ctx, name, 0) {
        Ok(program) => program,
        Err(e) => return Err(e),
    };

    let args = match arg_string_vec(ctx, name, 1) {
        Ok(args) => args,
        Err(e) => return Err(e),
    };

    let options = match arg_map_options(ctx, name, 2, allowed_options) {
        Ok(options) => options,
        Err(e) => return Err(e),
    };

    let mut command = Command::new(&program);
    command.args(&args);

    match options.string(ctx, "cwd") {
        Ok(Some(cwd)) => {
            command.current_dir(cwd);
        }
        Ok(None) => {}
        Err(e) => return Err(e),
    }

    match options.bool(ctx, "clear_env") {
        Ok(Some(true)) => {
            command.env_clear();
        }
        Ok(_) => {}
        Err(e) => return Err(e),
    }

    match options.string_map(ctx, "env") {
        Ok(Some(vars)) => {
            for (key, value) in vars {
                if key.is_empty() || key.contains('=') || key.contains('\0') || value.contains('\0')
                {
                    return Err(fail(format!(
                        "{name}() option \"env\" has an invalid variable {key:?}"
                    )));
                }

                command.env(key, value);
            }
        }
        Ok(None) => {}
        Err(e) => return Err(e),
    }

    Ok((command, program, options))
}

fn start_error(name: &str, program: &str, e: io::Error) -> FireError {
    fail(format!("{name}() failed to start '{program}': {e}"))
}

/// A `process:Output`.
fn output_object(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    status: ExitStatus,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<FireBindedCell, FireError> {
    let code = match status.code() {
        Some(code) => int_cell(code as isize),
        None => nil_cell(),
    };

    let stdout = string_cell(ctx, String::from_utf8_lossy(stdout).into_owned());
    let stderr = string_cell(ctx, String::from_utf8_lossy(stderr).into_owned());

    new_typed_object(
        ctx,
        types.output,
        vec![
            ("code", code),
            ("success", bool_cell(status.success())),
            ("stdout", stdout),
            ("stderr", stderr),
        ],
    )
}

/// `process:run(cmd, args, options?)`: runs the command to the end and
/// returns its `process:Output`. A non-zero exit code is not an error.
///
/// Options: `"cwd"` (string), `"env"` (map of string to string, added to
/// the environment), `"clear_env"` (bool), `"stdin"` (string written to the
/// child's input, then closed).
fn run(ctx: &mut FireNativeFunctionCallContext, types: Types) -> Result<FireBindedCell, FireError> {
    let name = "process:run";

    let (mut command, program, options) = match build_command(ctx, name, &RUN_OPTIONS) {
        Ok(built) => built,
        Err(e) => return Err(e),
    };

    let input = match options.string(ctx, "stdin") {
        Ok(input) => input,
        Err(e) => return Err(e),
    };

    command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return Err(start_error(name, &program, e)),
    };

    // The input is written before the output is read: a child that writes
    // a lot before reading all of a large input would wait forever. Use
    // `spawn` with pipes for that.
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        match stdin.write_all(input.as_bytes()) {
            Ok(()) => {}
            // The child may exit without reading its input.
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => {}
            Err(e) => {
                return Err(fail(format!(
                    "{name}() failed to write to '{program}': {e}"
                )));
            }
        }
    }

    match child.wait_with_output() {
        Ok(output) => output_object(ctx, types, output.status, &output.stdout, &output.stderr),
        Err(e) => Err(fail(format!(
            "{name}() failed to wait for '{program}': {e}"
        ))),
    }
}

/// `process:spawn(cmd, args, options?)`: starts the command and returns a
/// `process:Child` without waiting.
///
/// Options: those of `run` except that `"stdin"`, `"stdout"` and
/// `"stderr"` are `"inherit"`, `"pipe"` or `"null"` (by default stdin is
/// `"null"`, stdout and stderr are `"pipe"`).
fn spawn(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "process:spawn";

    let (mut command, program, options) = match build_command(ctx, name, &SPAWN_OPTIONS) {
        Ok(built) => built,
        Err(e) => return Err(e),
    };

    let modes = [
        ("stdin", StreamMode::Null),
        ("stdout", StreamMode::Pipe),
        ("stderr", StreamMode::Pipe),
    ];

    let mut chosen = Vec::new();

    for (key, default) in modes {
        match stream_mode(ctx, &options, name, key, default) {
            Ok(mode) => chosen.push(mode),
            Err(e) => return Err(e),
        }
    }

    command
        .stdin(chosen[0].stdio())
        .stdout(chosen[1].stdio())
        .stderr(chosen[2].stdio());

    let child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return Err(start_error(name, &program, e)),
    };

    let id = CHILDREN.with(|children| children.insert(child));

    new_handle_object(ctx, types.child, id, vec![])
}

// ======================
// process:Child methods
// ======================

fn child_id(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    name: &str,
    arity: usize,
) -> Result<u64, FireError> {
    match expect_method_args(ctx, name, arity) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    receiver_handle_id(ctx, name, "process:Child", types.child)
}

/// `c.pid()`.
fn child_pid(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "process:Child.pid";

    let id = match child_id(ctx, types, name, 0) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    match CHILDREN.with(|children| children.with(id, name, |child| Ok(child.id()))) {
        Ok(pid) => Ok(int_cell(pid as isize)),
        Err(e) => Err(e),
    }
}

fn piped_stdin<'a>(name: &str, child: &'a mut Child) -> Result<&'a mut ChildStdin, FireError> {
    match child.stdin.as_mut() {
        Some(stdin) => Ok(stdin),

        None => Err(fail(format!(
            "{name}() needs stdin as \"pipe\" (spawn option \"stdin\"), or it was closed"
        ))),
    }
}

/// `c.write(s)`: writes `s` to the child's stdin (spawned with `"stdin" =
/// "pipe"`).
fn child_write(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "process:Child.write";

    let id = match child_id(ctx, types, name, 1) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let text = match arg_string(ctx, name, 1) {
        Ok(text) => text,
        Err(e) => return Err(e),
    };

    let result = CHILDREN.with(|children| {
        children.with(id, name, |child| {
            let stdin = match piped_stdin(name, child) {
                Ok(stdin) => stdin,
                Err(e) => return Err(e),
            };

            match stdin
                .write_all(text.as_bytes())
                .and_then(|()| stdin.flush())
            {
                Ok(()) => Ok(()),
                Err(e) => Err(fail(format!("{name}() failed to write: {e}"))),
            }
        })
    });

    match result {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `c.close_stdin()`: closes the child's stdin so it sees the end of its
/// input. No effect if it is already closed.
fn child_close_stdin(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "process:Child.close_stdin";

    let id = match child_id(ctx, types, name, 0) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    match CHILDREN.with(|children| {
        children.with(id, name, |child| {
            drop(child.stdin.take());
            Ok(())
        })
    }) {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `c.try_wait()`: the `process:Output` if the child has exited (with empty
/// `stdout` and `stderr`: read them with `wait()`), or `nil` while it runs.
/// Never blocks.
fn child_try_wait(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "process:Child.try_wait";

    let id = match child_id(ctx, types, name, 0) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let status = CHILDREN.with(|children| {
        children.with(id, name, |child| match child.try_wait() {
            Ok(status) => Ok(status),
            Err(e) => Err(fail(format!("{name}() failed: {e}"))),
        })
    });

    match status {
        Ok(Some(status)) => output_object(ctx, types, status, &[], &[]),
        Ok(None) => nil(),
        Err(e) => Err(e),
    }
}

/// `c.wait()`: waits for the child to exit and returns its
/// `process:Output` with everything it wrote to piped stdout and stderr.
/// The handle is closed afterwards. Blocks every Fire thread.
fn child_wait(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "process:Child.wait";

    let id = match child_id(ctx, types, name, 0) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let mut child = match CHILDREN.with(|children| children.take(id, name)) {
        Ok(child) => child,
        Err(e) => return Err(e),
    };

    // Close stdin first, so a child reading its input sees the end of it
    // instead of waiting forever.
    drop(child.stdin.take());

    match child.wait_with_output() {
        Ok(output) => output_object(ctx, types, output.status, &output.stdout, &output.stderr),
        Err(e) => Err(fail(format!("{name}() failed: {e}"))),
    }
}

/// `c.kill()`: kills the child (no effect if it already exited). Call
/// `wait()` afterwards to collect it.
fn child_kill(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "process:Child.kill";

    let id = match child_id(ctx, types, name, 0) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    match CHILDREN.with(|children| {
        children.with(id, name, |child| match child.kill() {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::InvalidInput => Ok(()),
            Err(e) => Err(fail(format!("{name}() failed: {e}"))),
        })
    }) {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `c.close()`: releases the handle without waiting; the child keeps
/// running. Closing twice does nothing.
fn child_close(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "process:Child.close";

    let id = match child_id(ctx, types, name, 0) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    CHILDREN.with(|children| drop(children.close(id)));

    nil()
}
