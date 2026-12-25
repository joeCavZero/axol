//! The methods of built-in values: `[3, 1].sort()`, `"a,b".split(",")`,
//! `t.join()`. They need no import.
//!
//! Fire asks a hook for `x.name` when `x` has no field or member called
//! `name`, so the fields of an object, a type or a module always win. There
//! is one hook per name, whatever the kind of `x`: each file here lists the
//! methods of a kind of value, and `register` groups them by name and picks
//! the implementation by the kind of argument 0, the receiver.
//!
//! The map methods `has`, `remove`, `len` and `keys` are Fire's own, and are
//! found before these.
//!
//! Errors count a method's arguments without the receiver: in
//! `v.insert("a", 1)`, `"a"` is argument 1.

mod callback;
mod map;
mod object;
mod string;
mod vec;

use std::collections::BTreeMap;

use fire::prelude::*;

use crate::standard::thread;
use crate::standard::utils::*;

/// A method's name and implementation. The implementation gets the receiver
/// as argument 0, already checked to be of the right kind.
pub type AxolMethod = (&'static str, AxolNativeFunction);

/// The methods of each kind of value. The kinds are the names `kind_name`
/// gives.
pub fn tables() -> [(&'static str, Vec<AxolMethod>); 7] {
    [
        ("vec", vec::METHODS.to_vec()),
        ("string", string::METHODS.to_vec()),
        ("map", map::METHODS.to_vec()),
        ("object", object::OBJECT_METHODS.to_vec()),
        ("type", object::NAMES_METHODS.to_vec()),
        ("module", object::NAMES_METHODS.to_vec()),
        ("thread", thread::methods().to_vec()),
    ]
}

/// Registers every method of every kind of value in `unit`.
pub fn register(fire: &mut FireEnv, unit: &mut FireUnit) -> Result<(), FireError> {
    let mut by_name: BTreeMap<&'static str, Vec<(&'static str, AxolNativeFunction)>> =
        BTreeMap::new();

    for (kind, methods) in tables() {
        for (name, method) in methods {
            by_name.entry(name).or_default().push((kind, method));
        }
    }

    for (name, implementations) in by_name {
        match unit
            .register_custom_access(fire, name, move |ctx| dispatch(ctx, name, &implementations))
        {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    Ok(())
}

fn dispatch(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    implementations: &[(&'static str, AxolNativeFunction)],
) -> Result<FireBindedCell, FireError> {
    let kind = kind_name(ctx, &arg(ctx, 0));

    match implementations.iter().find(|(of, _)| *of == kind) {
        Some((_, method)) => method(ctx),
        None => Err(fail(format!("{name}() is not supported for {kind}"))),
    }
}

// ======================
// Arguments
// ======================

/// `<name>() expected <expected> as argument N, got <kind>`.
pub(crate) fn argument_error(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
    expected: &str,
) -> FireError {
    fail(format!(
        "{name}() expected {expected} as argument {index}, got {}",
        kind_name(ctx, &arg(ctx, index))
    ))
}

fn string_argument(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<String, FireError> {
    match string_of(ctx, &arg(ctx, index)) {
        Some(value) => Ok(value),
        None => Err(argument_error(ctx, name, index, "a string")),
    }
}

/// An index, a size or a count: an `int` that is not negative.
pub(crate) fn index_argument(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<usize, FireError> {
    match arg(ctx, index) {
        FireCell::Int(value) => match usize::try_from(value) {
            Ok(value) => Ok(value),

            Err(_) => Err(fail(format!(
                "{name}() expected a non-negative int as argument {index}, got {value}"
            ))),
        },

        _ => Err(argument_error(ctx, name, index, "an int")),
    }
}

/// The items of the vector in argument `index` (0 is the receiver).
fn vec_argument<'a>(
    ctx: &'a FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<&'a [FireBindedCell], FireError> {
    if let FireCell::Reference(ptr) = arg(ctx, index)
        && let Some(FireValue::Box(FireBox::Vector(vector))) = ctx.get_value(ptr)
    {
        return Ok(&vector.values);
    }

    Err(argument_error(ctx, name, index, "a vec"))
}

/// The map in argument `index` (0 is the receiver).
fn map_argument<'a>(
    ctx: &'a FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<&'a FireMap, FireError> {
    if let FireCell::Reference(ptr) = arg(ctx, index)
        && let Some(FireValue::Box(FireBox::Map(map))) = ctx.get_value(ptr)
    {
        return Ok(map);
    }

    Err(argument_error(ctx, name, index, "a map"))
}

/// The `start` and `end` of a `slice(start, end)` over `count` items (named
/// by `of`, for errors): `end` is not included.
fn slice_arguments(
    ctx: &FireNativeFunctionCallContext,
    count: usize,
    of: &str,
) -> Result<(usize, usize), FireError> {
    let start = match index_argument(ctx, "slice", 1) {
        Ok(start) => start,
        Err(e) => return Err(e),
    };

    let end = match index_argument(ctx, "slice", 2) {
        Ok(end) => end,
        Err(e) => return Err(e),
    };

    if end > count {
        return Err(fail(format!(
            "slice() index {end} is out of range for a {of}"
        )));
    }

    if start > end {
        return Err(fail(format!("slice() start {start} is after end {end}")));
    }

    Ok((start, end))
}

// ======================
// Freezing
// ======================

/// `x.freeze()`: `x` itself, which can no longer change, nor can the
/// vectors, maps and objects inside it. A string never changes anyway.
fn freeze(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args(ctx, "freeze", 0) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let receiver = arg(ctx, 0);

    match ctx.env_mut().freeze(&receiver) {
        Ok(()) => Ok(FireBinded::Mutable(receiver)),
        Err(e) => Err(e),
    }
}

/// `x.is_frozen()`: always true for a string.
fn is_frozen(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args(ctx, "is_frozen", 0) {
        Ok(()) => Ok(bool_cell(ctx.env().is_frozen(&arg(ctx, 0)))),
        Err(e) => Err(e),
    }
}
