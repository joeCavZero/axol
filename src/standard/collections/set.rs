//! `collections:Set`: values without repetition, in the order they came.
//!
//! The items are the keys of a map of Fire, whose values are all `true`.

use fire::prelude::*;

use super::container::*;
use super::{key_cell, key_hint, key_of};
use crate::standard::utils::*;

const KEYS: &str = "int, uint, byte, bool or string";

#[derive(Clone, Copy)]
struct Set {
    container: AxolContainer,
    items: FireNamePoolPtr,
}

type Method = fn(&mut FireNativeFunctionCallContext, Set) -> Result<FireBindedCell, FireError>;

pub fn setup(fire: &mut FireEnv, module: &mut FireUnit) -> Result<(), FireError> {
    let set = Set {
        container: AxolContainer::new(fire, module, SET, &[ITEMS_FIELD]),
        items: fire.ensure_pooled_name_ptr(ITEMS_FIELD.to_string()),
    };

    let methods: [(&str, Method); 14] = [
        ("add", add),
        ("remove", remove),
        ("has", has),
        ("len", len),
        ("is_empty", is_empty),
        ("clear", clear),
        ("values", values),
        ("union", union),
        ("intersection", intersection),
        ("difference", difference),
        ("is_subset", is_subset),
        ("is_superset", is_superset),
        ("is_disjoint", is_disjoint),
        ("copy", copy),
    ];

    for (name, method) in methods {
        add_method(fire, set.container.type_ptr, name, move |ctx| {
            method(ctx, set)
        });
    }

    module.register_immutable_native_function(fire, "set", move |ctx| new(ctx, set))
}

fn new_set(
    ctx: &mut FireNativeFunctionCallContext,
    set: Set,
    items: FireMap,
) -> Result<FireBindedCell, FireError> {
    let items = ctx.create_mutable_box_binded_cell(FireBox::Map(items));

    new_typed_object(ctx, set.container.type_ptr, vec![(ITEMS_FIELD, items)])
}

/// `collections:set(items?)`: `items` is a vec, and may repeat values.
fn new(ctx: &mut FireNativeFunctionCallContext, set: Set) -> Result<FireBindedCell, FireError> {
    let name = "collections:set";

    match expect_args_range(ctx, name, 0, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let mut items = FireMap::new_empty();

    if ctx.args_len() == 1 {
        let values = match arg_vec(ctx, name, 0) {
            Ok(values) => values,
            Err(e) => return Err(e),
        };

        for (index, value) in values.iter().enumerate() {
            match key_of(ctx, value.value()) {
                Some(key) => items.insert(key, bool_cell(true)),

                None => {
                    let kind = kind_name(ctx, value.value());

                    return Err(fail(format!(
                        "{name}() expected a vec of {KEYS} as argument 1, but item {index} is {kind}{}",
                        key_hint(kind)
                    )));
                }
            }
        }
    }

    new_set(ctx, set, items)
}

impl Set {
    /// Where the items of the set that `name` was called on are.
    fn items(
        self,
        ctx: &FireNativeFunctionCallContext,
        name: &str,
        args: usize,
    ) -> Result<FireHeapPtr, FireError> {
        match self.container.receiver(ctx, name, args) {
            Ok(object) => reference_field(ctx, name, object, self.items),
            Err(e) => Err(e),
        }
    }

    /// `items`, to change them.
    fn items_mut(
        self,
        ctx: &FireNativeFunctionCallContext,
        name: &str,
        args: usize,
    ) -> Result<FireHeapPtr, FireError> {
        match self.container.receiver_mut(ctx, name, args) {
            Ok(object) => reference_field(ctx, name, object, self.items),
            Err(e) => Err(e),
        }
    }

    /// The items of the receiver of a method without arguments.
    fn receiver_items<'a>(
        self,
        ctx: &'a FireNativeFunctionCallContext,
        name: &str,
    ) -> Result<&'a FireMap, FireError> {
        match self.items(ctx, name, 0) {
            Ok(items) => map_at(ctx, name, items),
            Err(e) => Err(e),
        }
    }

    /// The items of the receiver and of the set in argument 1.
    fn both<'a>(
        self,
        ctx: &'a FireNativeFunctionCallContext,
        name: &str,
    ) -> Result<(&'a FireMap, &'a FireMap), FireError> {
        let left = match self.items(ctx, name, 1) {
            Ok(items) => items,
            Err(e) => return Err(e),
        };

        let right = match self.container.object(ctx, &arg(ctx, 1)) {
            Some(other) => match reference_field(ctx, name, other, self.items) {
                Ok(items) => items,
                Err(e) => return Err(e),
            },

            None => {
                return Err(fail(format!(
                    "{name}() expected a {SET} as argument 1, got {}",
                    kind_name(ctx, &arg(ctx, 1))
                )));
            }
        };

        match (map_at(ctx, name, left), map_at(ctx, name, right)) {
            (Ok(left), Ok(right)) => Ok((left, right)),
            (Err(e), _) | (_, Err(e)) => Err(e),
        }
    }
}

/// The value in argument 1, which has to be one that a map takes as a key.
fn key_argument(ctx: &FireNativeFunctionCallContext, name: &str) -> Result<FireMapKey, FireError> {
    let cell = arg(ctx, 1);

    match key_of(ctx, &cell) {
        Some(key) => Ok(key),

        None => {
            let kind = kind_name(ctx, &cell);

            Err(fail(format!(
                "{name}() expected {KEYS} as argument 1, got {kind}{}",
                key_hint(kind)
            )))
        }
    }
}

/// `s.add(x)`: whether it is new.
fn add(ctx: &mut FireNativeFunctionCallContext, set: Set) -> Result<FireBindedCell, FireError> {
    let name = "collections:Set.add";

    let items = match set.items_mut(ctx, name, 1) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    let key = match key_argument(ctx, name) {
        Ok(key) => key,
        Err(e) => return Err(e),
    };

    match map_at_mut(ctx, name, items) {
        Ok(items) => {
            let is_new = !items.has(&key);

            if is_new {
                items.insert(key, bool_cell(true));
            }

            Ok(bool_cell(is_new))
        }

        Err(e) => Err(e),
    }
}

/// `s.remove(x)`: whether it was there.
fn remove(ctx: &mut FireNativeFunctionCallContext, set: Set) -> Result<FireBindedCell, FireError> {
    let name = "collections:Set.remove";

    let items = match set.items_mut(ctx, name, 1) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    let key = match key_argument(ctx, name) {
        Ok(key) => key,
        Err(e) => return Err(e),
    };

    match map_at_mut(ctx, name, items) {
        Ok(items) => Ok(bool_cell(items.remove(&key).is_some())),
        Err(e) => Err(e),
    }
}

/// `s.has(x)`.
fn has(ctx: &mut FireNativeFunctionCallContext, set: Set) -> Result<FireBindedCell, FireError> {
    let name = "collections:Set.has";

    let items = match set.items(ctx, name, 1) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    let key = match key_argument(ctx, name) {
        Ok(key) => key,
        Err(e) => return Err(e),
    };

    match map_at(ctx, name, items) {
        Ok(items) => Ok(bool_cell(items.has(&key))),
        Err(e) => Err(e),
    }
}

/// `s.len()`.
fn len(ctx: &mut FireNativeFunctionCallContext, set: Set) -> Result<FireBindedCell, FireError> {
    match set.receiver_items(ctx, "collections:Set.len") {
        Ok(items) => Ok(int_cell(usize_to_int(items.len()))),
        Err(e) => Err(e),
    }
}

/// `s.is_empty()`.
fn is_empty(
    ctx: &mut FireNativeFunctionCallContext,
    set: Set,
) -> Result<FireBindedCell, FireError> {
    match set.receiver_items(ctx, "collections:Set.is_empty") {
        Ok(items) => Ok(bool_cell(items.is_empty())),
        Err(e) => Err(e),
    }
}

/// `s.clear()`.
fn clear(ctx: &mut FireNativeFunctionCallContext, set: Set) -> Result<FireBindedCell, FireError> {
    let name = "collections:Set.clear";

    let items = match set.items_mut(ctx, name, 0) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    match map_at_mut(ctx, name, items) {
        Ok(items) => {
            *items = FireMap::new_empty();
            nil()
        }

        Err(e) => Err(e),
    }
}

/// `s.values()`: a new vec, in the order the items came.
fn values(ctx: &mut FireNativeFunctionCallContext, set: Set) -> Result<FireBindedCell, FireError> {
    let keys: Vec<FireMapKey> = match set.receiver_items(ctx, "collections:Set.values") {
        Ok(items) => items.keys().cloned().collect(),
        Err(e) => return Err(e),
    };

    let values = keys.iter().map(|key| key_cell(ctx, key)).collect();

    Ok(vec_cell(ctx, values))
}

/// The keys of `items` for which `keep` is true.
fn filtered(items: &FireMap, keep: impl Fn(&FireMapKey) -> bool) -> FireMap {
    let mut kept = FireMap::new_empty();

    for key in items.keys().filter(|key| keep(key)) {
        kept.insert(key.clone(), bool_cell(true));
    }

    kept
}

/// `s.union(other)`: the items of `s` and then the new ones of `other`.
fn union(ctx: &mut FireNativeFunctionCallContext, set: Set) -> Result<FireBindedCell, FireError> {
    let items = match set.both(ctx, "collections:Set.union") {
        Ok((left, right)) => {
            let mut items = left.clone();

            for key in right.keys() {
                items.insert(key.clone(), bool_cell(true));
            }

            items
        }

        Err(e) => return Err(e),
    };

    new_set(ctx, set, items)
}

/// `s.intersection(other)`: the items of `s` that `other` has.
fn intersection(
    ctx: &mut FireNativeFunctionCallContext,
    set: Set,
) -> Result<FireBindedCell, FireError> {
    let items = match set.both(ctx, "collections:Set.intersection") {
        Ok((left, right)) => filtered(left, |key| right.has(key)),
        Err(e) => return Err(e),
    };

    new_set(ctx, set, items)
}

/// `s.difference(other)`: the items of `s` that `other` does not have.
fn difference(
    ctx: &mut FireNativeFunctionCallContext,
    set: Set,
) -> Result<FireBindedCell, FireError> {
    let items = match set.both(ctx, "collections:Set.difference") {
        Ok((left, right)) => filtered(left, |key| !right.has(key)),
        Err(e) => return Err(e),
    };

    new_set(ctx, set, items)
}

/// Whether `right` has every item of `left`.
fn contains_all(left: &FireMap, right: &FireMap) -> bool {
    left.len() <= right.len() && left.keys().all(|key| right.has(key))
}

/// `s.is_subset(other)`: whether `other` has all of `s`.
fn is_subset(
    ctx: &mut FireNativeFunctionCallContext,
    set: Set,
) -> Result<FireBindedCell, FireError> {
    match set.both(ctx, "collections:Set.is_subset") {
        Ok((left, right)) => Ok(bool_cell(contains_all(left, right))),
        Err(e) => Err(e),
    }
}

/// `s.is_superset(other)`: whether `s` has all of `other`.
fn is_superset(
    ctx: &mut FireNativeFunctionCallContext,
    set: Set,
) -> Result<FireBindedCell, FireError> {
    match set.both(ctx, "collections:Set.is_superset") {
        Ok((left, right)) => Ok(bool_cell(contains_all(right, left))),
        Err(e) => Err(e),
    }
}

/// `s.is_disjoint(other)`: whether they have no item in common.
fn is_disjoint(
    ctx: &mut FireNativeFunctionCallContext,
    set: Set,
) -> Result<FireBindedCell, FireError> {
    match set.both(ctx, "collections:Set.is_disjoint") {
        Ok((left, right)) => Ok(bool_cell(!left.keys().any(|key| right.has(key)))),
        Err(e) => Err(e),
    }
}

/// `s.copy()`: a new set, which is not frozen.
fn copy(ctx: &mut FireNativeFunctionCallContext, set: Set) -> Result<FireBindedCell, FireError> {
    let items = match set.receiver_items(ctx, "collections:Set.copy") {
        Ok(items) => items.clone(),
        Err(e) => return Err(e),
    };

    new_set(ctx, set, items)
}
