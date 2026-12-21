use fire::prelude::*;

/// The string a cell references, or an error if it is not a string.
pub fn cell_to_string(
    ctx: &FireNativeFunctionCallContext,
    cell: &FireBindedCell,
) -> Result<String, FireError> {
    match cell.value() {
        FireCell::Reference(ptr) => match ctx.get_value(*ptr) {
            Some(FireValue::Box(FireBox::String(value))) => Ok(value.clone()),

            Some(_) => Err(FireError::CannotCallValue(
                "expected string value".to_string(),
            )),

            None => Err(FireError::CannotCallValue(
                "got missing heap string value".to_string(),
            )),
        },

        _ => Err(FireError::CannotCallValue(
            "expected string value".to_string(),
        )),
    }
}

/// Fails with `<name>() takes no arguments` when the call got any argument.
pub fn expect_no_args(ctx: &FireNativeFunctionCallContext, name: &str) -> Result<(), FireError> {
    if ctx.args_len() == 0 {
        Ok(())
    } else {
        Err(FireError::CannotCallValue(format!(
            "{name}() takes no arguments"
        )))
    }
}

pub fn nil() -> Result<FireBindedCell, FireError> {
    Ok(FireBinded::Mutable(FireCell::Nil))
}

pub fn string_cell(ctx: &mut FireNativeFunctionCallContext, value: String) -> FireBindedCell {
    let ptr = ctx.create_box(FireBox::String(value));

    FireBinded::Mutable(FireCell::Reference(ptr))
}
