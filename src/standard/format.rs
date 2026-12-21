//! Turns Fire values into text. `io:print` and `strings:from` both use it,
//! so a value prints the same way everywhere.
//!
//! Strings print as they are at the top level and quoted inside containers;
//! vectors as `[1, "a"]`, maps as `{"a" = 1}` in insertion order, objects
//! through their `__string` method when they have one and otherwise as
//! `object {x = 1}` (fields sorted, methods hidden), modules as
//! `module {...}`. A container that holds itself prints `<cycle>`.

use std::collections::HashSet;

use fire::prelude::*;

use crate::standard::utils::*;

/// Every cell formatted at the top level, separated by spaces.
pub fn format_cells(
    ctx: &mut FireNativeFunctionCallContext,
    cells: &[FireCell],
) -> Result<String, FireError> {
    let mut out = String::new();
    let mut visiting = HashSet::new();

    for (index, cell) in cells.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }

        match format_cell(ctx, cell, false, &mut out, &mut visiting) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    Ok(out)
}

/// Writes `cell` to `out`. `nested` is true inside a vector, map, object or
/// module, where strings are quoted. `visiting` holds the containers being
/// formatted, so a container that holds itself prints `<cycle>`.
fn format_cell(
    ctx: &mut FireNativeFunctionCallContext,
    cell: &FireCell,
    nested: bool,
    out: &mut String,
    visiting: &mut HashSet<FireHeapPtr>,
) -> Result<(), FireError> {
    match cell {
        FireCell::Nil => out.push_str("nil"),
        FireCell::Bool(v) => out.push_str(&v.to_string()),
        FireCell::Int(v) => out.push_str(&v.to_string()),
        FireCell::Uint(v) => out.push_str(&v.to_string()),
        FireCell::Byte(v) => out.push_str(&v.to_string()),
        FireCell::Float32(v) => out.push_str(&v.to_string()),
        FireCell::Float64(v) => out.push_str(&v.to_string()),

        FireCell::Reference(ptr) => {
            return format_value(ctx, *ptr, nested, out, visiting);
        }
    }

    Ok(())
}

/// Writes the heap value at `ptr` to `out` (see `format_cell`).
fn format_value(
    ctx: &mut FireNativeFunctionCallContext,
    ptr: FireHeapPtr,
    nested: bool,
    out: &mut String,
    visiting: &mut HashSet<FireHeapPtr>,
) -> Result<(), FireError> {
    let value = match ctx.get_value(ptr) {
        Some(value) => value.clone(),

        None => {
            out.push_str("<missing heap value>");
            return Ok(());
        }
    };

    let is_container = matches!(
        value,
        FireValue::Box(FireBox::Vector(_))
            | FireValue::Box(FireBox::Map(_))
            | FireValue::Box(FireBox::Object(_))
            | FireValue::Box(FireBox::Module(_))
    );

    if is_container {
        if visiting.contains(&ptr) {
            out.push_str("<cycle>");
            return Ok(());
        }

        visiting.insert(ptr);
    }

    let result = match value {
        FireValue::Cell(cell) => format_cell(ctx, &cell, nested, out, visiting),

        FireValue::Box(FireBox::String(s)) => {
            if nested {
                out.push_str(&format!("{s:?}"));
            } else {
                out.push_str(&s);
            }

            Ok(())
        }

        FireValue::Box(FireBox::Vector(vector)) => {
            format_vector(ctx, &vector.values, out, visiting)
        }

        FireValue::Box(FireBox::Map(map)) => format_map(ctx, &map, out, visiting),

        FireValue::Box(FireBox::Object(object)) => format_object(ctx, ptr, &object, out, visiting),

        FireValue::Box(FireBox::Module(module)) => {
            out.push_str("module ");
            format_named_fields(ctx, &module.members, false, out, visiting)
        }

        FireValue::Box(FireBox::Function(_)) => {
            out.push_str("<function>");
            Ok(())
        }

        FireValue::Box(FireBox::Operation(_)) => {
            out.push_str("<operation>");
            Ok(())
        }

        FireValue::Box(FireBox::Thread(_)) => {
            out.push_str("<thread>");
            Ok(())
        }

        FireValue::Box(FireBox::Type(_)) => {
            out.push_str("<type>");
            Ok(())
        }
    };

    if is_container {
        visiting.remove(&ptr);
    }

    result
}

/// `[1, 2, "a"]`
fn format_vector(
    ctx: &mut FireNativeFunctionCallContext,
    values: &[FireBindedCell],
    out: &mut String,
    visiting: &mut HashSet<FireHeapPtr>,
) -> Result<(), FireError> {
    out.push('[');

    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }

        match format_cell(ctx, value.value(), true, out, visiting) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    out.push(']');

    Ok(())
}

/// `{"a" = 1, 2 = [3]}`, in insertion order, like a map literal.
fn format_map(
    ctx: &mut FireNativeFunctionCallContext,
    map: &FireMap,
    out: &mut String,
    visiting: &mut HashSet<FireHeapPtr>,
) -> Result<(), FireError> {
    out.push('{');

    for (index, (key, value)) in map.entries().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }

        out.push_str(&key.describe());
        out.push_str(" = ");

        match format_cell(ctx, value.value(), true, out, visiting) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    out.push('}');

    Ok(())
}

/// The result of the object's `__string` method when it has one, otherwise
/// `object {x = 1, y = 2}` without its methods.
fn format_object(
    ctx: &mut FireNativeFunctionCallContext,
    object_ptr: FireHeapPtr,
    object: &FireObject,
    out: &mut String,
    visiting: &mut HashSet<FireHeapPtr>,
) -> Result<(), FireError> {
    match try_object_str(ctx, object_ptr, object) {
        Ok(Some(text)) => {
            out.push_str(&text);
            return Ok(());
        }

        Ok(None) => {}

        Err(e) => return Err(e),
    }

    out.push_str("object ");
    format_named_fields(ctx, &object.fields, true, out, visiting)
}

/// `{a = 1, b = 2}` sorted by name. With `skip_callables`, fields holding a
/// function or an operation are left out.
fn format_named_fields(
    ctx: &mut FireNativeFunctionCallContext,
    fields: &std::collections::HashMap<FireNamePoolPtr, FireBindedCell>,
    skip_callables: bool,
    out: &mut String,
    visiting: &mut HashSet<FireHeapPtr>,
) -> Result<(), FireError> {
    let mut named = Vec::new();

    for (name, value) in fields.iter() {
        if skip_callables && is_callable(ctx, value.value()) {
            continue;
        }

        let name = match ctx.env().get_pooled_name(*name) {
            Some(name) => name.clone(),
            None => format!("#{}", name.0),
        };

        named.push((name, value.value().clone()));
    }

    named.sort_by(|(left, _), (right, _)| left.cmp(right));

    out.push('{');

    for (index, (name, value)) in named.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }

        out.push_str(name);
        out.push_str(" = ");

        match format_cell(ctx, value, true, out, visiting) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    out.push('}');

    Ok(())
}

fn is_callable(ctx: &FireNativeFunctionCallContext, cell: &FireCell) -> bool {
    match cell {
        FireCell::Reference(ptr) => matches!(
            ctx.get_value(*ptr),
            Some(FireValue::Box(FireBox::Function(_)))
                | Some(FireValue::Box(FireBox::Operation(_)))
        ),

        _ => false,
    }
}

/// Calls the object's `__string` field when it is a function. A method gets the
/// object as its first argument (`p.__string()` is `p.__string(p)`), so `__string` is
/// declared as `func __string(self) { ... }`.
fn try_object_str(
    ctx: &mut FireNativeFunctionCallContext,
    object_ptr: FireHeapPtr,
    object: &FireObject,
) -> Result<Option<String>, FireError> {
    let string_name = ctx.env_mut().ensure_pooled_name_ptr("__string".to_string());

    let str_method = match object.fields.get(&string_name) {
        Some(method) => method.clone(),
        None => return Ok(None),
    };

    let is_function = match str_method.value() {
        FireCell::Reference(ptr) => matches!(
            ctx.get_value(*ptr),
            Some(FireValue::Box(FireBox::Function(_)))
        ),

        _ => false,
    };

    if !is_function {
        return Ok(None);
    }

    let self_cell = FireBinded::Mutable(FireCell::Reference(object_ptr));

    let thread = ctx.thread();
    let unit = ctx.unit().clone();

    let result = match call_function_sync(ctx.env_mut(), thread, &unit, str_method, vec![self_cell])
    {
        Ok(result) => result,
        Err(e) => return Err(e),
    };

    match cell_to_string(ctx, &result) {
        Ok(text) => Ok(Some(text)),

        Err(_) => Err(FireError::CannotCallValue(
            "__string must return a string".to_string(),
        )),
    }
}
