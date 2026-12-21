//! The `is` and `impls` operations.
//!
//! - `x is T` is a nominal check. Built-in types match by kind, with no
//!   numeric coercion (`1 is uint` is false). For a custom type, the object
//!   must have a `__type` field holding a type equal to `T`.
//! - `x impls T` is a structural check. Built-in types match like `is`, and
//!   for a custom type the object must have every field `T` declares (the
//!   rule `as T` uses). The right side may also be a vec of types, and then
//!   any of them may match.
//!
//! `vec` and `map` are opaque: only the kind is checked, never the items.

use fire::prelude::*;

/// Field naming an object's nominal type, used by `is`. It is an ecosystem
/// convention: Fire itself does not know this name.
const TYPE_FIELD: &str = "__type";

pub fn is(ctx: &mut FireNativeOperationCallContext) -> Result<FireBindedCell, FireError> {
    let left_value = match resolve_cell(ctx, ctx.get_left_cell().value()) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    let right_value = match resolve_cell(ctx, ctx.get_right_cell().value()) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    let expected_type = match &right_value {
        FireValue::Box(FireBox::Type(expected_type)) => expected_type,

        _ => {
            return Err(FireError::CannotCallValue(
                "is expected a type on the right side".into(),
            ));
        }
    };

    let result = match value_matches_type(ctx, &left_value, expected_type, Check::Is) {
        Ok(result) => result,
        Err(e) => return Err(e),
    };

    Ok(FireBinded::Mutable(FireCell::Bool(result)))
}

pub fn implements(ctx: &mut FireNativeOperationCallContext) -> Result<FireBindedCell, FireError> {
    let left_value = match resolve_cell(ctx, ctx.get_left_cell().value()) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    let right_value = match resolve_cell(ctx, ctx.get_right_cell().value()) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    let result = match &right_value {
        FireValue::Box(FireBox::Type(expected_type)) => {
            match value_matches_type(ctx, &left_value, expected_type, Check::Implements) {
                Ok(result) => result,
                Err(e) => return Err(e),
            }
        }

        FireValue::Box(FireBox::Vector(vector)) => {
            match value_implements_any(ctx, &left_value, vector) {
                Ok(result) => result,
                Err(e) => return Err(e),
            }
        }

        _ => {
            return Err(FireError::CannotCallValue(
                "impls expected a type or a vec of types on the right side".into(),
            ));
        }
    };

    Ok(FireBinded::Mutable(FireCell::Bool(result)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Is,
    Implements,
}

/// A reference becomes the heap value it points to; any other cell is
/// returned as a value.
fn resolve_cell(
    ctx: &FireNativeOperationCallContext,
    cell: &FireCell,
) -> Result<FireValue, FireError> {
    match cell {
        FireCell::Reference(ptr) => match ctx.get_value(*ptr) {
            Some(value) => Ok(value.clone()),
            None => Err(FireError::HeapValueNotFound(*ptr)),
        },

        cell => Ok(FireValue::Cell(cell.clone())),
    }
}

/// `value impls [T1, T2, ...]`: true when any of the types matches.
fn value_implements_any(
    ctx: &mut FireNativeOperationCallContext,
    value: &FireValue,
    types: &FireVector,
) -> Result<bool, FireError> {
    let mut expected_types = Vec::new();

    for item in &types.values {
        match resolve_cell(ctx, item.value()) {
            Ok(FireValue::Box(FireBox::Type(expected_type))) => {
                expected_types.push(expected_type);
            }

            Ok(_) => {
                return Err(FireError::CannotCallValue(
                    "impls expected a vec containing only types".into(),
                ));
            }

            Err(e) => return Err(e),
        }
    }

    for expected_type in expected_types.iter() {
        match value_matches_type(ctx, value, expected_type, Check::Implements) {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(e) => return Err(e),
        }
    }

    Ok(false)
}

fn value_matches_type(
    ctx: &mut FireNativeOperationCallContext,
    value: &FireValue,
    expected: &FireType,
    check: Check,
) -> Result<bool, FireError> {
    let result = match expected {
        FireType::Any => check == Check::Implements,

        FireType::Nil => matches!(value, FireValue::Cell(FireCell::Nil)),
        FireType::Int => matches!(value, FireValue::Cell(FireCell::Int(_))),
        FireType::Uint => matches!(value, FireValue::Cell(FireCell::Uint(_))),
        FireType::Float32 => matches!(value, FireValue::Cell(FireCell::Float32(_))),
        FireType::Float64 => matches!(value, FireValue::Cell(FireCell::Float64(_))),
        FireType::Byte => matches!(value, FireValue::Cell(FireCell::Byte(_))),
        FireType::Bool => matches!(value, FireValue::Cell(FireCell::Bool(_))),

        FireType::String => matches!(value, FireValue::Box(FireBox::String(_))),
        FireType::Object => matches!(value, FireValue::Box(FireBox::Object(_))),
        FireType::Vector => matches!(value, FireValue::Box(FireBox::Vector(_))),
        FireType::Map => matches!(value, FireValue::Box(FireBox::Map(_))),
        FireType::Type => matches!(value, FireValue::Box(FireBox::Type(_))),
        FireType::Module => matches!(value, FireValue::Box(FireBox::Module(_))),
        FireType::Function => matches!(value, FireValue::Box(FireBox::Function(_))),
        FireType::Operator => matches!(value, FireValue::Box(FireBox::Operation(_))),
        FireType::Thread => matches!(value, FireValue::Box(FireBox::Thread(_))),

        FireType::Custom(expected_custom) => match value {
            FireValue::Box(FireBox::Object(object)) => match check {
                Check::Is => match object_is_custom_type(ctx, object, expected_custom) {
                    Ok(result) => result,
                    Err(e) => return Err(e),
                },

                Check::Implements => object_implements_custom_type(object, expected_custom),
            },

            _ => false,
        },
    };

    Ok(result)
}

/// The object has every field the type declares.
fn object_implements_custom_type(object: &FireObject, expected: &FireCustomType) -> bool {
    expected
        .fields
        .keys()
        .all(|name| object.fields.contains_key(name))
}

/// The object's `__type` field holds a custom type equal to `expected`.
fn object_is_custom_type(
    ctx: &mut FireNativeOperationCallContext,
    object: &FireObject,
    expected: &FireCustomType,
) -> Result<bool, FireError> {
    let type_name_ptr = ctx.env_mut().ensure_pooled_name_ptr(TYPE_FIELD.to_string());

    let type_cell = match object.fields.get(&type_name_ptr) {
        Some(cell) => cell,
        None => return Ok(false),
    };

    match resolve_cell(ctx, type_cell.value()) {
        Ok(FireValue::Box(FireBox::Type(FireType::Custom(actual_custom)))) => {
            Ok(actual_custom.equals(expected))
        }

        Ok(_) => Ok(false),

        Err(e) => Err(e),
    }
}
