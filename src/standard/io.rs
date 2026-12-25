use std::io::{self, BufRead, IsTerminal, Read, Write};

use fire::prelude::*;

use crate::standard::format::format_cells;
use crate::standard::utils::*;

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let functions: [(&str, AxolNativeFunction); 10] = [
        ("print", print),
        ("println", println),
        ("eprint", eprint),
        ("eprintln", eprintln),
        ("flush", flush),
        ("read_line", read_line),
        ("read_all", read_all),
        ("read_byte", read_byte),
        ("clear_screen", clear_screen),
        ("is_terminal", is_terminal),
    ];

    for (name, function) in functions {
        match module.register_immutable_native_function(fire, name, function) {
            Ok(()) => {}

            Err(e) => {
                return Err(e);
            }
        }
    }

    Ok(module)
}

// ======================
// Output
// ======================

#[derive(Clone, Copy)]
enum Stream {
    Stdout,
    Stderr,
}

fn print(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    print_args(ctx, Stream::Stdout, false, "io:print()")
}

fn println(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    print_args(ctx, Stream::Stdout, true, "io:println()")
}

fn eprint(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    print_args(ctx, Stream::Stderr, false, "io:eprint()")
}

fn eprintln(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    print_args(ctx, Stream::Stderr, true, "io:eprintln()")
}

/// Formats every argument, separated by spaces, and writes them with one
/// write and one flush.
fn print_args(
    ctx: &mut FireNativeFunctionCallContext,
    stream: Stream,
    newline: bool,
    name: &str,
) -> Result<FireBindedCell, FireError> {
    let mut text = match format_args(ctx) {
        Ok(text) => text,
        Err(e) => return Err(e),
    };

    if newline {
        text.push('\n');
    }

    match write_stream(stream, &text) {
        Ok(()) => nil(),

        Err(_) => Err(FireError::CannotCallValue(match stream {
            Stream::Stdout => format!("{name} failed to write stdout"),
            Stream::Stderr => format!("{name} failed to write stderr"),
        })),
    }
}

fn write_stream(stream: Stream, text: &str) -> io::Result<()> {
    match stream {
        Stream::Stdout => {
            let mut stdout = io::stdout().lock();

            match stdout.write_all(text.as_bytes()) {
                Ok(()) => stdout.flush(),
                Err(e) => Err(e),
            }
        }

        Stream::Stderr => {
            let mut stderr = io::stderr().lock();

            match stderr.write_all(text.as_bytes()) {
                Ok(()) => stderr.flush(),
                Err(e) => Err(e),
            }
        }
    }
}

fn flush(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "io:flush") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match io::stdout().flush() {
        Ok(()) => nil(),

        Err(_) => Err(FireError::CannotCallValue(
            "io:flush() failed to flush stdout".into(),
        )),
    }
}

fn clear_screen(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "io:clear_screen") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match write_stream(Stream::Stdout, "\x1B[2J\x1B[1;1H") {
        Ok(()) => nil(),

        Err(_) => Err(FireError::CannotCallValue(
            "io:clear_screen() failed to write stdout".into(),
        )),
    }
}

/// `io:is_terminal(stream)`: whether `"stdin"`, `"stdout"` or `"stderr"` is a
/// terminal, and not a file or a pipe.
fn is_terminal(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "io:is_terminal";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let stream = match arg_string(ctx, name, 0) {
        Ok(stream) => stream,
        Err(e) => return Err(e),
    };

    match stream.as_str() {
        "stdin" => Ok(bool_cell(io::stdin().is_terminal())),
        "stdout" => Ok(bool_cell(io::stdout().is_terminal())),
        "stderr" => Ok(bool_cell(io::stderr().is_terminal())),

        _ => Err(fail(format!(
            "{name}() got an unknown stream {stream:?}: use \"stdin\", \"stdout\" or \"stderr\""
        ))),
    }
}

// ======================
// Input
// ======================

/// The next line without its `\n` / `\r\n`, or `nil` at the end of input.
fn read_line(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "io:read_line") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let mut buffer = String::new();

    match io::stdin().lock().read_line(&mut buffer) {
        Ok(0) => return nil(),
        Ok(_) => {}

        Err(_) => {
            return Err(FireError::CannotCallValue(
                "io:read_line() failed to read stdin".into(),
            ));
        }
    }

    if buffer.ends_with('\n') {
        buffer.pop();

        if buffer.ends_with('\r') {
            buffer.pop();
        }
    }

    Ok(string_cell(ctx, buffer))
}

fn read_all(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "io:read_all") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let mut buffer = String::new();

    match io::stdin().lock().read_to_string(&mut buffer) {
        Ok(_) => Ok(string_cell(ctx, buffer)),

        Err(_) => Err(FireError::CannotCallValue(
            "io:read_all() failed to read stdin".into(),
        )),
    }
}

/// The next byte, or `nil` at the end of input.
fn read_byte(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "io:read_byte") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let mut buffer = [0u8; 1];

    match io::stdin().lock().read(&mut buffer) {
        Ok(0) => nil(),
        Ok(_) => Ok(FireBinded::Mutable(FireCell::Byte(buffer[0]))),

        Err(_) => Err(FireError::CannotCallValue(
            "io:read_byte() failed to read stdin".into(),
        )),
    }
}

/// Every argument formatted at the top level, separated by spaces.
fn format_args(ctx: &mut FireNativeFunctionCallContext) -> Result<String, FireError> {
    let mut cells = Vec::new();

    for index in 0..ctx.args_len() {
        match ctx.get_arg_cell(index) {
            Some(arg) => cells.push(arg.value().clone()),
            None => break,
        }
    }

    format_cells(ctx, &cells)
}
