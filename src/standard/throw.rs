//! The global `throw(value)`: fails with a string or a number, which is the
//! whole error message. Like any other error, `try ... else` catches it, and
//! uncaught it ends the program with code 1.

use fire::prelude::*;

use crate::standard::utils::*;

pub fn throw(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_args(ctx, "throw", 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let cell = arg(ctx, 0);

    let value = match &cell {
        FireCell::Int(_)
        | FireCell::Uint(_)
        | FireCell::Byte(_)
        | FireCell::Float32(_)
        | FireCell::Float64(_) => FireValue::Cell(cell),

        _ => match string_of(ctx, &cell) {
            Some(text) => FireValue::Box(FireBox::String(text)),
            None => return Err(arg_error(ctx, "throw", 0, "a string or a number")),
        },
    };

    Err(FireError::UserError(vec![value]))
}
