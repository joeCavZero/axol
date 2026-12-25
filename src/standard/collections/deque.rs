//! `collections:Deque`: a queue open at both ends.

use fire::prelude::*;

use super::container::*;
use super::ring::*;
use crate::standard::methods::index_argument;
use crate::standard::utils::*;

#[derive(Clone, Copy)]
struct Deque {
    container: AxolContainer,
    ring: AxolRing,
}

type Method = fn(&mut FireNativeFunctionCallContext, Deque) -> Result<FireBindedCell, FireError>;

pub fn setup(fire: &mut FireEnv, module: &mut FireUnit) -> Result<(), FireError> {
    let deque = Deque {
        container: AxolContainer::new(fire, module, DEQUE, &RING_FIELDS),
        ring: AxolRing::new(fire),
    };

    let methods: [(&str, Method); 11] = [
        ("push_back", push_back),
        ("push_front", push_front),
        ("pop_back", pop_back),
        ("pop_front", pop_front),
        ("front", front),
        ("back", back),
        ("get", get),
        ("len", len),
        ("is_empty", is_empty),
        ("clear", clear),
        ("values", values),
    ];

    for (name, method) in methods {
        add_method(fire, deque.container.type_ptr, name, move |ctx| {
            method(ctx, deque)
        });
    }

    module.register_immutable_native_function(fire, "deque", move |ctx| new(ctx, deque))
}

/// `collections:deque(items?)`: `items` is a vec, from the front to the back.
fn new(ctx: &mut FireNativeFunctionCallContext, deque: Deque) -> Result<FireBindedCell, FireError> {
    let name = "collections:deque";

    match expect_args_range(ctx, name, 0, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let items = if ctx.args_len() == 1 {
        match arg_vec(ctx, name, 0) {
            Ok(items) => items,
            Err(e) => return Err(e),
        }
    } else {
        Vec::new()
    };

    let fields = AxolRing::fields(ctx, items);

    new_typed_object(ctx, deque.container.type_ptr, fields)
}

/// `d.push_back(x)`.
fn push_back(
    ctx: &mut FireNativeFunctionCallContext,
    deque: Deque,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:Deque.push_back";

    let object = match deque.container.receiver_mut(ctx, name, 1) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    let item = FireBinded::Mutable(arg(ctx, 1));

    match deque.ring.push_back(ctx, name, object, item) {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `d.push_front(x)`.
fn push_front(
    ctx: &mut FireNativeFunctionCallContext,
    deque: Deque,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:Deque.push_front";

    let object = match deque.container.receiver_mut(ctx, name, 1) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    let item = FireBinded::Mutable(arg(ctx, 1));

    match deque.ring.push_front(ctx, name, object, item) {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// An item, or `nil` for none.
fn optional(item: Result<Option<FireBindedCell>, FireError>) -> Result<FireBindedCell, FireError> {
    match item {
        Ok(Some(item)) => Ok(item),
        Ok(None) => nil(),
        Err(e) => Err(e),
    }
}

/// `d.pop_back()`: the last item, taken out, or `nil`.
fn pop_back(
    ctx: &mut FireNativeFunctionCallContext,
    deque: Deque,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:Deque.pop_back";

    match deque.container.receiver_mut(ctx, name, 0) {
        Ok(object) => optional(deque.ring.pop_back(ctx, name, object)),
        Err(e) => Err(e),
    }
}

/// `d.pop_front()`: the first item, taken out, or `nil`.
fn pop_front(
    ctx: &mut FireNativeFunctionCallContext,
    deque: Deque,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:Deque.pop_front";

    match deque.container.receiver_mut(ctx, name, 0) {
        Ok(object) => optional(deque.ring.pop_front(ctx, name, object)),
        Err(e) => Err(e),
    }
}

/// `d.front()`: the first item, or `nil`.
fn front(
    ctx: &mut FireNativeFunctionCallContext,
    deque: Deque,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:Deque.front";

    match deque.container.receiver(ctx, name, 0) {
        Ok(object) => optional(deque.ring.get(ctx, name, object, 0)),
        Err(e) => Err(e),
    }
}

/// `d.back()`: the last item, or `nil`.
fn back(
    ctx: &mut FireNativeFunctionCallContext,
    deque: Deque,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:Deque.back";

    let object = match deque.container.receiver(ctx, name, 0) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    match deque.ring.len(ctx, name, object) {
        Ok(0) => nil(),
        Ok(len) => optional(deque.ring.get(ctx, name, object, len - 1)),
        Err(e) => Err(e),
    }
}

/// `d.get(i)`: counted from the front; an error out of range.
fn get(ctx: &mut FireNativeFunctionCallContext, deque: Deque) -> Result<FireBindedCell, FireError> {
    let name = "collections:Deque.get";

    let object = match deque.container.receiver(ctx, name, 1) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    let index = match index_argument(ctx, name, 1) {
        Ok(index) => index,
        Err(e) => return Err(e),
    };

    match deque.ring.get(ctx, name, object, index) {
        Ok(Some(item)) => Ok(item),

        Ok(None) => match deque.ring.len(ctx, name, object) {
            Ok(len) => Err(fail(format!(
                "{name}() index {index} is out of range for a deque of {len} items"
            ))),
            Err(e) => Err(e),
        },

        Err(e) => Err(e),
    }
}

/// `d.len()`.
fn len(ctx: &mut FireNativeFunctionCallContext, deque: Deque) -> Result<FireBindedCell, FireError> {
    let name = "collections:Deque.len";

    let object = match deque.container.receiver(ctx, name, 0) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    match deque.ring.len(ctx, name, object) {
        Ok(len) => Ok(int_cell(usize_to_int(len))),
        Err(e) => Err(e),
    }
}

/// `d.is_empty()`.
fn is_empty(
    ctx: &mut FireNativeFunctionCallContext,
    deque: Deque,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:Deque.is_empty";

    let object = match deque.container.receiver(ctx, name, 0) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    match deque.ring.len(ctx, name, object) {
        Ok(len) => Ok(bool_cell(len == 0)),
        Err(e) => Err(e),
    }
}

/// `d.clear()`.
fn clear(
    ctx: &mut FireNativeFunctionCallContext,
    deque: Deque,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:Deque.clear";

    let object = match deque.container.receiver_mut(ctx, name, 0) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    match deque.ring.clear(ctx, name, object) {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `d.values()`: a new vec, from the front to the back.
fn values(
    ctx: &mut FireNativeFunctionCallContext,
    deque: Deque,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:Deque.values";

    let object = match deque.container.receiver(ctx, name, 0) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    match deque.ring.values(ctx, name, object) {
        Ok(values) => Ok(vec_cell(ctx, values)),
        Err(e) => Err(e),
    }
}
