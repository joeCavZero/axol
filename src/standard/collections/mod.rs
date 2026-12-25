//! The `collections` module: `Set`, `Deque`, `PriorityQueue` and `SortedMap`.
//!
//! A collection is an object whose items are in vectors and maps of Fire, held by
//! internal fields (`__items` and others). The garbage collector follows them
//! as in any other object, so a collection is not a handle: nothing
//! has to be closed. Rust only keeps numbers, and those are fields too.
//!
//! What the types share is in `container`; `channels` uses it too.

pub mod container;
mod deque;
mod priority_queue;
pub mod ring;
mod set;
mod sorted_map;

use fire::prelude::*;

use crate::standard::utils::*;

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    for setup in [
        set::setup,
        deque::setup,
        priority_queue::setup,
        sorted_map::setup,
    ] {
        match setup(fire, &mut module) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    Ok(module)
}

// ======================
// Keys
// ======================

/// The key that `cell` is, if it is one of those a map takes.
fn key_of(ctx: &FireNativeFunctionCallContext, cell: &FireCell) -> Option<FireMapKey> {
    match ctx.env().get_value_from_cell(deref_cell(ctx, cell)) {
        Ok(value) => FireMapKey::from_value(&value).ok(),
        Err(_) => None,
    }
}

/// What an error about a key says after the kind it got.
fn key_hint(kind: &str) -> &'static str {
    match kind {
        "object" => ": objects are compared by identity, use a key such as an id",
        _ => "",
    }
}

/// A new cell with the value of `key`.
fn key_cell(ctx: &mut FireNativeFunctionCallContext, key: &FireMapKey) -> FireBindedCell {
    match key {
        FireMapKey::Int(value) => int_cell(*value),
        FireMapKey::Uint(value) => uint_cell(*value),
        FireMapKey::Byte(value) => byte_cell(*value),
        FireMapKey::Bool(value) => bool_cell(*value),
        FireMapKey::String(value) => string_cell(ctx, value.clone()),
    }
}
