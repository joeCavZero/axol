//! `collections:PriorityQueue`: the item that goes out is the one with the
//! smallest (or the largest) priority.
//!
//! It is a binary heap in a vector of Fire, with an entry `[priority, number,
//! value]` for each item. The number counts the items that ever came in, and
//! decides between equal priorities: the first to come goes out first.

use std::cmp::Ordering;

use fire::prelude::*;

use super::container::*;
use crate::standard::methods::argument_error;
use crate::standard::utils::*;

const NEXT_FIELD: &str = "__next";
const MAX_FIELD: &str = "__max";
const PRIORITIES_FIELD: &str = "__priorities";

const FIELDS: [&str; 4] = [ITEMS_FIELD, NEXT_FIELD, MAX_FIELD, PRIORITIES_FIELD];

#[derive(Clone, Copy)]
struct Queue {
    container: AxolContainer,
    items: FireNamePoolPtr,

    /// The number of the next item.
    next: FireNamePoolPtr,

    /// Whether the largest priority goes out first.
    max: FireNamePoolPtr,

    /// The kind of the priorities, a string; `nil` before the first one.
    priorities: FireNamePoolPtr,
}

type Method = fn(&mut FireNativeFunctionCallContext, Queue) -> Result<FireBindedCell, FireError>;

pub fn setup(fire: &mut FireEnv, module: &mut FireUnit) -> Result<(), FireError> {
    let container = AxolContainer::new(fire, module, PRIORITY_QUEUE, &FIELDS);
    let [items, next, max, priorities] =
        FIELDS.map(|name| fire.ensure_pooled_name_ptr(name.to_string()));

    let queue = Queue {
        container,
        items,
        next,
        max,
        priorities,
    };

    let methods: [(&str, Method); 7] = [
        ("push", push),
        ("pop", pop),
        ("peek", peek),
        ("peek_priority", peek_priority),
        ("len", len),
        ("is_empty", is_empty),
        ("clear", clear),
    ];

    for (name, method) in methods {
        add_method(fire, container.type_ptr, name, move |ctx| {
            method(ctx, queue)
        });
    }

    module.register_immutable_native_function(fire, "priority_queue", move |ctx| new(ctx, queue))
}

/// `collections:priority_queue(options?)`: `"order"` is `"min"` or `"max"`.
fn new(ctx: &mut FireNativeFunctionCallContext, queue: Queue) -> Result<FireBindedCell, FireError> {
    let name = "collections:priority_queue";

    match expect_args_range(ctx, name, 0, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let options = match arg_map_options(ctx, name, 0, &["order"]) {
        Ok(options) => options,
        Err(e) => return Err(e),
    };

    let max = match options.string(ctx, "order") {
        Ok(None) => false,

        Ok(Some(order)) => match order.as_str() {
            "min" => false,
            "max" => true,

            _ => {
                return Err(fail(format!(
                    "{name}() got an unknown order {order:?}: use \"min\" or \"max\""
                )));
            }
        },

        Err(e) => return Err(e),
    };

    let items = vec_cell(ctx, Vec::new());

    new_typed_object(
        ctx,
        queue.container.type_ptr,
        vec![
            (ITEMS_FIELD, items),
            (NEXT_FIELD, int_cell(0)),
            (MAX_FIELD, bool_cell(max)),
        ],
    )
}

// ======================
// The heap
// ======================

/// The part `index` of an entry: its priority, its number or its value.
fn part(ctx: &FireNativeFunctionCallContext, entry: &FireBindedCell, index: usize) -> FireCell {
    if let FireCell::Reference(ptr) = entry.value()
        && let Some(FireValue::Box(FireBox::Vector(entry))) = ctx.get_value(*ptr)
        && let Some(part) = entry.get(index)
    {
        return deref_cell(ctx, part.value());
    }

    FireCell::Nil
}

/// The order of two priorities. They are of the same kind, and none is NaN.
fn compare(ctx: &FireNativeFunctionCallContext, left: &FireCell, right: &FireCell) -> Ordering {
    match (left, right) {
        (FireCell::Int(left), FireCell::Int(right)) => left.cmp(right),
        (FireCell::Uint(left), FireCell::Uint(right)) => left.cmp(right),
        (FireCell::Byte(left), FireCell::Byte(right)) => left.cmp(right),

        (FireCell::Float32(left), FireCell::Float32(right)) => {
            left.partial_cmp(right).unwrap_or(Ordering::Equal)
        }

        (FireCell::Float64(left), FireCell::Float64(right)) => {
            left.partial_cmp(right).unwrap_or(Ordering::Equal)
        }

        (FireCell::Reference(left), FireCell::Reference(right)) => {
            match (ctx.get_value(*left), ctx.get_value(*right)) {
                (
                    Some(FireValue::Box(FireBox::String(left))),
                    Some(FireValue::Box(FireBox::String(right))),
                ) => left.cmp(right),
                _ => Ordering::Equal,
            }
        }

        _ => Ordering::Equal,
    }
}

/// Whether the entry `left` goes out before `right`.
fn is_before(
    ctx: &FireNativeFunctionCallContext,
    max: bool,
    left: &FireBindedCell,
    right: &FireBindedCell,
) -> bool {
    let order = compare(ctx, &part(ctx, left, 0), &part(ctx, right, 0));
    let order = if max { order.reverse() } else { order };

    order
        .then_with(|| compare(ctx, &part(ctx, left, 1), &part(ctx, right, 1)))
        .is_lt()
}

/// Moves the last entry up to its place.
fn sift_up(ctx: &FireNativeFunctionCallContext, max: bool, entries: &mut [FireBindedCell]) {
    let mut index = entries.len().saturating_sub(1);

    while index > 0 {
        let parent = (index - 1) / 2;

        if !is_before(ctx, max, &entries[index], &entries[parent]) {
            return;
        }

        entries.swap(index, parent);
        index = parent;
    }
}

/// Moves the first entry down to its place.
fn sift_down(ctx: &FireNativeFunctionCallContext, max: bool, entries: &mut [FireBindedCell]) {
    let mut index = 0;

    loop {
        let left = 2 * index + 1;
        let right = left + 1;

        if left >= entries.len() {
            return;
        }

        let child = if right < entries.len() && is_before(ctx, max, &entries[right], &entries[left])
        {
            right
        } else {
            left
        };

        if !is_before(ctx, max, &entries[child], &entries[index]) {
            return;
        }

        entries.swap(index, child);
        index = child;
    }
}

impl Queue {
    fn is_max(self, ctx: &FireNativeFunctionCallContext, object: FireHeapPtr) -> bool {
        matches!(field(ctx, object, self.max), Some(FireCell::Bool(true)))
    }

    /// The entries of the receiver of a method without arguments.
    fn entries<'a>(
        self,
        ctx: &'a FireNativeFunctionCallContext,
        name: &str,
    ) -> Result<&'a [FireBindedCell], FireError> {
        let object = match self.container.receiver(ctx, name, 0) {
            Ok(object) => object,
            Err(e) => return Err(e),
        };

        match reference_field(ctx, name, object, self.items) {
            Ok(items) => vec_at(ctx, name, items),
            Err(e) => Err(e),
        }
    }
}

// ======================
// Methods
// ======================

/// `q.push(value, priority)`. The first priority says of which kind all of them
/// are.
fn push(
    ctx: &mut FireNativeFunctionCallContext,
    queue: Queue,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:PriorityQueue.push";

    let object = match queue.container.receiver_mut(ctx, name, 2) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    let priority = arg(ctx, 2);
    let kind = kind_name(ctx, &priority);

    if !["int", "uint", "byte", "f32", "f64", "string"].contains(&kind) {
        return Err(argument_error(ctx, name, 2, "a number or a string"));
    }

    let is_nan = match priority {
        FireCell::Float32(priority) => priority.is_nan(),
        FireCell::Float64(priority) => priority.is_nan(),
        _ => false,
    };

    if is_nan {
        return Err(fail(format!("{name}() the priority can't be NaN")));
    }

    let first_kind = match field(ctx, object, queue.priorities) {
        Some(cell) => string_of(ctx, &cell),
        None => None,
    };

    if let Some(first_kind) = &first_kind
        && first_kind != kind
    {
        return Err(argument_error(
            ctx,
            name,
            2,
            &format!("{first_kind}, like the first priority,"),
        ));
    }

    let items = match reference_field(ctx, name, object, queue.items) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    let number = match number_field(ctx, name, object, queue.next) {
        Ok(number) => number,
        Err(e) => return Err(e),
    };

    let value = FireBinded::Mutable(arg(ctx, 1));
    let entry = vec![
        FireBinded::Mutable(priority),
        int_cell(usize_to_int(number)),
        value,
    ];
    let entry = vec_cell(ctx, entry);

    // Taken out to compare the entries, which are other values of the heap,
    // while they move.
    let mut entries = match vec_at_mut(ctx, name, items) {
        Ok(entries) => std::mem::take(entries),
        Err(e) => return Err(e),
    };

    entries.push(entry);
    sift_up(ctx, queue.is_max(ctx, object), &mut entries);

    match vec_at_mut(ctx, name, items) {
        Ok(items) => *items = entries,
        Err(e) => return Err(e),
    }

    if first_kind.is_none() {
        let kind = string_cell(ctx, kind.to_string());

        match set_field(ctx, object, queue.priorities, kind) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    match set_field(ctx, object, queue.next, int_cell(usize_to_int(number + 1))) {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `q.pop()`: the value that comes first, taken out, or `nil`.
fn pop(ctx: &mut FireNativeFunctionCallContext, queue: Queue) -> Result<FireBindedCell, FireError> {
    let name = "collections:PriorityQueue.pop";

    let object = match queue.container.receiver_mut(ctx, name, 0) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    let items = match reference_field(ctx, name, object, queue.items) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    let mut entries = match vec_at_mut(ctx, name, items) {
        Ok(entries) if entries.is_empty() => return nil(),
        Ok(entries) => std::mem::take(entries),
        Err(e) => return Err(e),
    };

    let first = entries.swap_remove(0);
    sift_down(ctx, queue.is_max(ctx, object), &mut entries);

    match vec_at_mut(ctx, name, items) {
        Ok(items) => *items = entries,
        Err(e) => return Err(e),
    }

    Ok(FireBinded::Mutable(part(ctx, &first, 2)))
}

/// `q.peek()`: the value that comes first, or `nil`.
fn peek(
    ctx: &mut FireNativeFunctionCallContext,
    queue: Queue,
) -> Result<FireBindedCell, FireError> {
    match queue.entries(ctx, "collections:PriorityQueue.peek") {
        Ok([]) => nil(),
        Ok([first, ..]) => Ok(FireBinded::Mutable(part(ctx, first, 2))),
        Err(e) => Err(e),
    }
}

/// `q.peek_priority()`: the priority of the value that comes first, or `nil`.
fn peek_priority(
    ctx: &mut FireNativeFunctionCallContext,
    queue: Queue,
) -> Result<FireBindedCell, FireError> {
    match queue.entries(ctx, "collections:PriorityQueue.peek_priority") {
        Ok([]) => nil(),
        Ok([first, ..]) => Ok(FireBinded::Mutable(part(ctx, first, 0))),
        Err(e) => Err(e),
    }
}

/// `q.len()`.
fn len(ctx: &mut FireNativeFunctionCallContext, queue: Queue) -> Result<FireBindedCell, FireError> {
    match queue.entries(ctx, "collections:PriorityQueue.len") {
        Ok(entries) => Ok(int_cell(usize_to_int(entries.len()))),
        Err(e) => Err(e),
    }
}

/// `q.is_empty()`.
fn is_empty(
    ctx: &mut FireNativeFunctionCallContext,
    queue: Queue,
) -> Result<FireBindedCell, FireError> {
    match queue.entries(ctx, "collections:PriorityQueue.is_empty") {
        Ok(entries) => Ok(bool_cell(entries.is_empty())),
        Err(e) => Err(e),
    }
}

/// `q.clear()`: the kind of the priorities stays.
fn clear(
    ctx: &mut FireNativeFunctionCallContext,
    queue: Queue,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:PriorityQueue.clear";

    let object = match queue.container.receiver_mut(ctx, name, 0) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    let items = match reference_field(ctx, name, object, queue.items) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    match vec_at_mut(ctx, name, items) {
        Ok(entries) => {
            *entries = Vec::new();
            nil()
        }

        Err(e) => Err(e),
    }
}
