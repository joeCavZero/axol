//! The `strings` module: building strings from other values.
//!
//! What works on an existing string is a method of the string itself
//! (`"a,b".split(",")`): see `methods::string`.

use fire::prelude::*;

use crate::standard::format::format_cells;
use crate::standard::utils::*;

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let functions: [(&str, AxolNativeFunction); 2] = [("from", from), ("from_bytes", from_bytes)];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => Ok(module),
        Err(e) => Err(e),
    }
}

/// `strings:from(value)`: the text `io:print(value)` writes.
fn from(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_args(ctx, "strings:from", 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let cell = match ctx.get_arg_cell(0) {
        Some(cell) => cell.value().clone(),
        None => FireCell::Nil,
    };

    match format_cells(ctx, &[cell]) {
        Ok(text) => Ok(string_cell(ctx, text)),
        Err(e) => Err(e),
    }
}

/// `strings:from_bytes(v)`: the string, or `nil` if `v` is not valid UTF-8.
fn from_bytes(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "strings:from_bytes";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let bytes = match arg_bytes(ctx, name, 0) {
        Ok(bytes) => bytes,
        Err(e) => return Err(e),
    };

    match String::from_utf8(bytes) {
        Ok(s) => Ok(string_cell(ctx, s)),
        Err(_) => nil(),
    }
}
