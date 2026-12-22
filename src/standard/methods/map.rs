//! The methods of maps that Fire does not have already (`has`, `remove`,
//! `len` and `keys` are Fire's). Entries keep their insertion order.

use fire::prelude::*;

use super::*;

pub const METHODS: [AxolMethod; 8] = [
    ("values", values),
    ("get", get),
    ("is_empty", is_empty),
    ("clear", clear),
    ("copy", copy),
    ("merge", merge),
    ("freeze", freeze),
    ("is_frozen", is_frozen),
];

/// Checks the arity and gives the receiver.
fn map_with_args<'a>(
    ctx: &'a FireNativeFunctionCallContext,
    name: &str,
    args: usize,
) -> Result<&'a FireMap, FireError> {
    match expect_method_args(ctx, name, args) {
        Ok(()) => map_argument(ctx, name, 0),
        Err(e) => Err(e),
    }
}

/// The receiver, to change it; an error if it is frozen.
fn map_mut<'a>(ctx: &'a mut FireNativeFunctionCallContext) -> Result<&'a mut FireMap, FireError> {
    match ctx.get_arg_value_mut(0) {
        Ok(FireValue::Box(FireBox::Map(map))) => Ok(map),
        Ok(_) => Err(FireError::ExpectedObject),
        Err(e) => Err(e),
    }
}

fn values(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match map_with_args(ctx, "values", 0) {
        Ok(map) => {
            let values = map.values().cloned().collect();

            Ok(vec_cell(ctx, values))
        }

        Err(e) => Err(e),
    }
}

/// `m.get(key)` / `m.get(key, default)`: `default` (or `nil`) when the key is
/// missing.
fn get(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args_range(ctx, "get", 1, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let map = match map_argument(ctx, "get", 0) {
        Ok(map) => map,
        Err(e) => return Err(e),
    };

    let key = match ctx.env().get_value_from_cell(arg(ctx, 1)) {
        Ok(value) => match FireMapKey::from_value(&value) {
            Ok(key) => key,
            Err(e) => return Err(e),
        },

        Err(e) => return Err(e),
    };

    match map.get(&key) {
        Some(value) => Ok(value.clone()),
        None => Ok(FireBinded::Mutable(arg(ctx, 2))),
    }
}

fn is_empty(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match map_with_args(ctx, "is_empty", 0) {
        Ok(map) => Ok(bool_cell(map.is_empty())),
        Err(e) => Err(e),
    }
}

fn clear(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args(ctx, "clear", 0) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match map_mut(ctx) {
        Ok(map) => {
            // Key by key instead of a new map, so that a `for each` over
            // this one notices the change. From the last one, which moves
            // no other entry.
            while let Some((key, _)) = map.entry_at(map.len().wrapping_sub(1)).cloned() {
                map.remove(&key);
            }

            nil()
        }

        Err(e) => Err(e),
    }
}

fn copy(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match map_with_args(ctx, "copy", 0) {
        Ok(map) => {
            let copy = map.clone();

            Ok(ctx.create_mutable_box_binded_cell(FireBox::Map(copy)))
        }

        Err(e) => Err(e),
    }
}

/// `m.merge(other)`: `other` wins on repeated keys, which keep their place in
/// `m`; it may be `m` itself.
fn merge(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args(ctx, "merge", 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let other = match map_argument(ctx, "merge", 1) {
        Ok(other) => other.clone(),
        Err(e) => return Err(e),
    };

    match map_mut(ctx) {
        Ok(map) => {
            for (key, value) in other.entries() {
                map.insert(key.clone(), value.clone());
            }

            nil()
        }

        Err(e) => Err(e),
    }
}
