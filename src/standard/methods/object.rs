//! The methods of objects, types and modules: the names they hold, and
//! freezing for objects.
//!
//! A field or member with the name of a method hides it.

use fire::prelude::*;

use super::*;

/// What types and modules have.
pub const NAMES_METHODS: [AxolMethod; 2] = [("len", len), ("keys", keys)];

pub const OBJECT_METHODS: [AxolMethod; 4] = [
    ("len", len),
    ("keys", keys),
    ("freeze", freeze),
    ("is_frozen", is_frozen),
];

/// The names the receiver holds, in alphabetical order. For an object, the
/// fields `io:println` shows: its methods (functions and operations) are left
/// out. For a type or a module, everything it declares.
fn names(ctx: &FireNativeFunctionCallContext, method: &str) -> Result<Vec<String>, FireError> {
    match expect_method_args(ctx, method, 0) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let value = match arg(ctx, 0) {
        FireCell::Reference(ptr) => ctx.get_value(ptr),
        _ => None,
    };

    let names: Vec<FireNamePoolPtr> = match value {
        Some(FireValue::Box(FireBox::Object(object))) => object
            .fields
            .iter()
            .filter(|(_, field)| !matches!(kind_name(ctx, field.value()), "function" | "operation"))
            .map(|(name, _)| *name)
            .collect(),

        Some(FireValue::Box(FireBox::Type(FireType::Custom(custom)))) => {
            custom.fields.keys().copied().collect()
        }

        Some(FireValue::Box(FireBox::Module(module))) => module.members.keys().copied().collect(),

        // A built-in type (`int`) declares nothing.
        _ => Vec::new(),
    };

    let mut names: Vec<String> = names
        .into_iter()
        .filter_map(|name| ctx.env().get_pooled_name(name).cloned())
        .collect();

    names.sort();

    Ok(names)
}

fn len(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match names(ctx, "len") {
        Ok(names) => Ok(int_cell(usize_to_int(names.len()))),
        Err(e) => Err(e),
    }
}

fn keys(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match names(ctx, "keys") {
        Ok(names) => Ok(string_vec_cell(ctx, names)),
        Err(e) => Err(e),
    }
}
