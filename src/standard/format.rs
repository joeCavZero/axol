//! Turns Fire values into text. `io:print` and `strings:from` both use it,
//! so a value prints the same way everywhere.
//!
//! Strings print as they are at the top level and quoted inside containers;
//! vectors as `[1, "a"]`, maps as `{"a" = 1}` in insertion order, objects
//! through their `__string` method when they have one and otherwise as
//! `object {x = 1}` (fields sorted, methods hidden), modules as
//! `module {...}`. The types of `collections` and `channels` print as
//! `collections:Deque [1, 2]`, without their internal fields. A container that
//! holds itself prints `<cycle>`, and one inside `MAX_LEVELS` others prints
//! `...`.
//!
//! What is left to write is kept in a list and not on the native stack, so
//! only the calls to `__string` use it, which `call_function` limits: a
//! `__string` that prints deep values costs the same as any other.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use fire::prelude::*;

use crate::standard::collections::container::shown;
use crate::standard::utils::*;

/// How many containers inside one another are printed.
const MAX_LEVELS: usize = 100;

/// An item of a container: its text, its value, or both with a `=` between them.
type Item = (Option<String>, Option<FireCell>);

/// Something left to write.
enum Piece {
    Text(Cow<'static, str>),

    /// A value. `nested` is true inside a container, where strings are quoted.
    Value {
        cell: FireCell,
        nested: bool,
    },

    /// The end of a container.
    Close(FireHeapPtr, &'static str),
}

/// Every cell formatted at the top level, separated by spaces.
pub fn format_cells(
    ctx: &mut FireNativeFunctionCallContext,
    cells: &[FireCell],
) -> Result<String, FireError> {
    let mut out = String::new();

    for (index, cell) in cells.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }

        match format_cell(ctx, cell, &mut out) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    Ok(out)
}

/// Writes `cell`, with everything inside it, to `out`.
fn format_cell(
    ctx: &mut FireNativeFunctionCallContext,
    cell: &FireCell,
    out: &mut String,
) -> Result<(), FireError> {
    // What is left, the next piece last.
    let mut pending = vec![Piece::Value {
        cell: cell.clone(),
        nested: false,
    }];

    // The containers around the current piece.
    let mut open = HashSet::new();

    while let Some(piece) = pending.pop() {
        match piece {
            Piece::Text(text) => out.push_str(&text),

            Piece::Close(ptr, end) => {
                open.remove(&ptr);
                out.push_str(end);
            }

            Piece::Value { cell, nested } => match cell {
                FireCell::Nil => out.push_str("nil"),
                FireCell::Bool(v) => out.push_str(&v.to_string()),
                FireCell::Int(v) => out.push_str(&v.to_string()),
                FireCell::Uint(v) => out.push_str(&v.to_string()),
                FireCell::Byte(v) => out.push_str(&v.to_string()),
                FireCell::Float32(v) => out.push_str(&v.to_string()),
                FireCell::Float64(v) => out.push_str(&v.to_string()),

                FireCell::Reference(ptr) => {
                    match format_value(ctx, ptr, nested, out, &mut pending, &mut open) {
                        Ok(()) => {}
                        Err(e) => return Err(e),
                    }
                }
            },
        }
    }

    Ok(())
}

/// Writes the heap value at `ptr` to `out`. Of a container, it only writes
/// the start: the rest goes to `pending`.
fn format_value(
    ctx: &mut FireNativeFunctionCallContext,
    ptr: FireHeapPtr,
    nested: bool,
    out: &mut String,
    pending: &mut Vec<Piece>,
    open: &mut HashSet<FireHeapPtr>,
) -> Result<(), FireError> {
    let value = match ctx.get_value(ptr) {
        Some(FireValue::Cell(cell)) => {
            pending.push(Piece::Value {
                cell: cell.clone(),
                nested,
            });
            return Ok(());
        }

        Some(FireValue::Box(value)) => value,

        None => {
            out.push_str("<missing heap value>");
            return Ok(());
        }
    };

    let is_container = matches!(
        value,
        FireBox::Vector(_) | FireBox::Map(_) | FireBox::Object(_) | FireBox::Module(_)
    );

    if is_container && open.contains(&ptr) {
        out.push_str("<cycle>");
        return Ok(());
    }

    if is_container && open.len() >= MAX_LEVELS {
        out.push_str("...");
        return Ok(());
    }

    // The items of the container: the text, the value, or both.
    let (start, items, end): (Cow<'static, str>, Vec<Item>, &str) = match value {
        FireBox::String(text) => {
            if nested {
                out.push_str(&format!("{text:?}"));
            } else {
                out.push_str(text);
            }

            return Ok(());
        }

        FireBox::Function(_) => {
            out.push_str("<function>");
            return Ok(());
        }

        FireBox::Operation(_) => {
            out.push_str("<operation>");
            return Ok(());
        }

        FireBox::Thread(_) => {
            out.push_str("<thread>");
            return Ok(());
        }

        FireBox::Type(_) => {
            out.push_str("<type>");
            return Ok(());
        }

        // `[1, 2, "a"]`
        FireBox::Vector(vector) => {
            let items = vector
                .values
                .iter()
                .map(|value| (None, Some(value.value().clone())))
                .collect();

            ("[".into(), items, "]")
        }

        // `{"a" = 1, 2 = [3]}`, in insertion order, like a map literal.
        FireBox::Map(map) => {
            let items = map
                .entries()
                .map(|(key, value)| (Some(key.describe()), Some(value.value().clone())))
                .collect();

            ("{".into(), items, "}")
        }

        FireBox::Module(module) => (
            "module {".into(),
            named_fields(ctx, &module.members, false),
            "}",
        ),

        // The result of its `__string` method when it has one, otherwise
        // `object {x = 1, y = 2}` without its methods.
        FireBox::Object(object) => {
            let object = object.clone();

            if let Some(shown) = shown(ctx, &object) {
                (shown.start.into(), shown.items, shown.end)
            } else {
                match try_object_str(ctx, ptr, &object) {
                    Ok(Some(text)) => {
                        out.push_str(&text);
                        return Ok(());
                    }

                    Ok(None) => {}
                    Err(e) => return Err(e),
                }

                (
                    "object {".into(),
                    named_fields(ctx, &object.fields, true),
                    "}",
                )
            }
        }
    };

    out.push_str(&start);
    open.insert(ptr);

    // `pending` is read from its end.
    pending.push(Piece::Close(ptr, end));

    for (index, (name, cell)) in items.into_iter().enumerate().rev() {
        let has_value = cell.is_some();

        if let Some(cell) = cell {
            pending.push(Piece::Value { cell, nested: true });
        }

        if let Some(name) = name {
            let equals = if has_value { " = " } else { "" };

            pending.push(Piece::Text(format!("{name}{equals}").into()));
        }

        if index > 0 {
            pending.push(Piece::Text(", ".into()));
        }
    }

    Ok(())
}

/// The fields sorted by name. With `skip_callables`, the ones holding a
/// function or an operation are left out.
fn named_fields(
    ctx: &FireNativeFunctionCallContext,
    fields: &HashMap<FireNamePoolPtr, FireBindedCell>,
    skip_callables: bool,
) -> Vec<Item> {
    let mut named = Vec::new();

    for (name, value) in fields.iter() {
        if skip_callables && is_callable(ctx, value.value()) {
            continue;
        }

        let name = match ctx.env().get_pooled_name(*name) {
            Some(name) => name.clone(),
            None => format!("#{}", name.0),
        };

        named.push((Some(name), Some(value.value().clone())));
    }

    named.sort_by(|(left, _), (right, _)| left.cmp(right));

    named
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

    let unit = ctx.unit().clone();

    let result = match call_function(ctx, &unit, str_method, vec![self_cell]) {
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
