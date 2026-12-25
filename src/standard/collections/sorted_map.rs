//! `collections:SortedMap`: a map whose keys are always in order.
//!
//! The keys are in order in a vector of Fire, where they are found by binary
//! search, and the values in a map of Fire.

use std::cmp::Ordering;

use fire::prelude::*;

use super::container::*;
use super::{key_hint, key_of};
use crate::standard::methods::argument_error;
use crate::standard::utils::*;

const KIND_FIELD: &str = "__key_kind";

const FIELDS: [&str; 3] = [KEYS_FIELD, ITEMS_FIELD, KIND_FIELD];

#[derive(Clone, Copy)]
struct SortedMap {
    container: AxolContainer,
    keys: FireNamePoolPtr,
    items: FireNamePoolPtr,

    /// The kind of the keys, a string; `nil` before the first one.
    kind: FireNamePoolPtr,
}

type Method =
    fn(&mut FireNativeFunctionCallContext, SortedMap) -> Result<FireBindedCell, FireError>;

pub fn setup(fire: &mut FireEnv, module: &mut FireUnit) -> Result<(), FireError> {
    let container = AxolContainer::new(fire, module, SORTED_MAP, &FIELDS);
    let [keys, items, kind] = FIELDS.map(|name| fire.ensure_pooled_name_ptr(name.to_string()));

    let map = SortedMap {
        container,
        keys,
        items,
        kind,
    };

    let methods: [(&str, Method); 12] = [
        ("set", set),
        ("get", get),
        ("has", has),
        ("remove", remove),
        ("len", len),
        ("is_empty", is_empty),
        ("clear", clear),
        ("keys", keys_of),
        ("values", values),
        ("first_key", first_key),
        ("last_key", last_key),
        ("range", range),
    ];

    for (name, method) in methods {
        add_method(fire, container.type_ptr, name, move |ctx| method(ctx, map));
    }

    module.register_immutable_native_function(fire, "sorted_map", move |ctx| new(ctx, map))
}

/// `collections:sorted_map()`.
fn new(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "collections:sorted_map") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let keys = vec_cell(ctx, Vec::new());
    let items = map_cell(ctx, Vec::new());

    new_typed_object(
        ctx,
        map.container.type_ptr,
        vec![(KEYS_FIELD, keys), (ITEMS_FIELD, items)],
    )
}

/// The order of the key in `cell` and `key`, which are of the same kind. Strings
/// go by code point, which is the order of their bytes.
fn compare(
    ctx: &FireNativeFunctionCallContext,
    cell: &FireBindedCell,
    key: &FireMapKey,
) -> Ordering {
    match (deref_cell(ctx, cell.value()), key) {
        (FireCell::Int(left), FireMapKey::Int(right)) => left.cmp(right),
        (FireCell::Uint(left), FireMapKey::Uint(right)) => left.cmp(right),
        (FireCell::Byte(left), FireMapKey::Byte(right)) => left.cmp(right),

        (FireCell::Reference(left), FireMapKey::String(right)) => match ctx.get_value(left) {
            Some(FireValue::Box(FireBox::String(left))) => left.cmp(right),
            _ => Ordering::Equal,
        },

        _ => Ordering::Equal,
    }
}

/// An object, and where its keys and its items are.
struct Parts {
    object: FireHeapPtr,
    keys: FireHeapPtr,
    items: FireHeapPtr,
}

impl SortedMap {
    fn parts(
        self,
        ctx: &FireNativeFunctionCallContext,
        name: &str,
        object: Result<FireHeapPtr, FireError>,
    ) -> Result<Parts, FireError> {
        let object = match object {
            Ok(object) => object,
            Err(e) => return Err(e),
        };

        let keys = match reference_field(ctx, name, object, self.keys) {
            Ok(keys) => keys,
            Err(e) => return Err(e),
        };

        match reference_field(ctx, name, object, self.items) {
            Ok(items) => Ok(Parts {
                object,
                keys,
                items,
            }),
            Err(e) => Err(e),
        }
    }

    /// The parts of the receiver.
    fn read(
        self,
        ctx: &FireNativeFunctionCallContext,
        name: &str,
        args: usize,
    ) -> Result<Parts, FireError> {
        self.parts(ctx, name, self.container.receiver(ctx, name, args))
    }

    /// `read`, to change them.
    fn write(
        self,
        ctx: &FireNativeFunctionCallContext,
        name: &str,
        args: usize,
    ) -> Result<Parts, FireError> {
        self.parts(ctx, name, self.container.receiver_mut(ctx, name, args))
    }

    /// The keys of the receiver of a method without arguments.
    fn receiver_keys<'a>(
        self,
        ctx: &'a FireNativeFunctionCallContext,
        name: &str,
    ) -> Result<&'a [FireBindedCell], FireError> {
        match self.read(ctx, name, 0) {
            Ok(parts) => vec_at(ctx, name, parts.keys),
            Err(e) => Err(e),
        }
    }

    /// The kind of the keys of `object`, `None` if it never had one.
    fn kind(self, ctx: &FireNativeFunctionCallContext, object: FireHeapPtr) -> Option<String> {
        match field(ctx, object, self.kind) {
            Some(cell) => string_of(ctx, &cell),
            None => None,
        }
    }

    /// The key in argument `index`, of the same kind as the others of `object`.
    fn key_argument(
        self,
        ctx: &FireNativeFunctionCallContext,
        name: &str,
        object: FireHeapPtr,
        index: usize,
    ) -> Result<FireMapKey, FireError> {
        let cell = arg(ctx, index);
        let kind = kind_name(ctx, &cell);

        let key = match key_of(ctx, &cell) {
            Some(key) if !matches!(key, FireMapKey::Bool(_)) => key,

            _ => {
                return Err(fail(format!(
                    "{name}() expected int, uint, byte or string as argument {index}, got {kind}{}",
                    key_hint(kind)
                )));
            }
        };

        match self.kind(ctx, object) {
            Some(first_kind) if first_kind != kind => Err(argument_error(
                ctx,
                name,
                index,
                &format!("{first_kind}, like the first key,"),
            )),

            _ => Ok(key),
        }
    }
}

/// `m.set(key, value)`. The first key says of which kind all of them are.
fn set(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:SortedMap.set";

    let parts = match map.write(ctx, name, 2) {
        Ok(parts) => parts,
        Err(e) => return Err(e),
    };

    let key = match map.key_argument(ctx, name, parts.object, 1) {
        Ok(key) => key,
        Err(e) => return Err(e),
    };

    let place = match vec_at(ctx, name, parts.keys) {
        Ok(keys) => keys.binary_search_by(|other| compare(ctx, other, &key)),
        Err(e) => return Err(e),
    };

    if map.kind(ctx, parts.object).is_none() {
        let kind = kind_name(ctx, &arg(ctx, 1)).to_string();
        let kind = string_cell(ctx, kind);

        match set_field(ctx, parts.object, map.kind, kind) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    if let Err(place) = place {
        let cell = FireBinded::Mutable(arg(ctx, 1));

        match vec_at_mut(ctx, name, parts.keys) {
            Ok(keys) => keys.insert(place, cell),
            Err(e) => return Err(e),
        }
    }

    let value = FireBinded::Mutable(arg(ctx, 2));

    match map_at_mut(ctx, name, parts.items) {
        Ok(items) => {
            items.insert(key, value);
            nil()
        }

        Err(e) => Err(e),
    }
}

/// `m.get(key, default?)`: `default`, or `nil`, without the key.
fn get(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:SortedMap.get";

    match expect_method_args_range(ctx, name, 1, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let object = map.container.receiver_with_any_args(ctx, name);

    let parts = match map.parts(ctx, name, object) {
        Ok(parts) => parts,
        Err(e) => return Err(e),
    };

    let key = match map.key_argument(ctx, name, parts.object, 1) {
        Ok(key) => key,
        Err(e) => return Err(e),
    };

    match map_at(ctx, name, parts.items) {
        Ok(items) => match items.get(&key) {
            Some(value) => Ok(value.clone()),
            None => Ok(FireBinded::Mutable(arg(ctx, 2))),
        },

        Err(e) => Err(e),
    }
}

/// `m.has(key)`.
fn has(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:SortedMap.has";

    let parts = match map.read(ctx, name, 1) {
        Ok(parts) => parts,
        Err(e) => return Err(e),
    };

    let key = match map.key_argument(ctx, name, parts.object, 1) {
        Ok(key) => key,
        Err(e) => return Err(e),
    };

    match map_at(ctx, name, parts.items) {
        Ok(items) => Ok(bool_cell(items.has(&key))),
        Err(e) => Err(e),
    }
}

/// `m.remove(key)`: whether it was there.
fn remove(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:SortedMap.remove";

    let parts = match map.write(ctx, name, 1) {
        Ok(parts) => parts,
        Err(e) => return Err(e),
    };

    let key = match map.key_argument(ctx, name, parts.object, 1) {
        Ok(key) => key,
        Err(e) => return Err(e),
    };

    let place = match vec_at(ctx, name, parts.keys) {
        Ok(keys) => match keys.binary_search_by(|other| compare(ctx, other, &key)) {
            Ok(place) => place,
            Err(_) => return Ok(bool_cell(false)),
        },

        Err(e) => return Err(e),
    };

    match vec_at_mut(ctx, name, parts.keys) {
        Ok(keys) => {
            keys.remove(place);
        }

        Err(e) => return Err(e),
    }

    match map_at_mut(ctx, name, parts.items) {
        Ok(items) => Ok(bool_cell(items.remove(&key).is_some())),
        Err(e) => Err(e),
    }
}

/// `m.len()`.
fn len(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    match map.receiver_keys(ctx, "collections:SortedMap.len") {
        Ok(keys) => Ok(int_cell(usize_to_int(keys.len()))),
        Err(e) => Err(e),
    }
}

/// `m.is_empty()`.
fn is_empty(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    match map.receiver_keys(ctx, "collections:SortedMap.is_empty") {
        Ok(keys) => Ok(bool_cell(keys.is_empty())),
        Err(e) => Err(e),
    }
}

/// `m.clear()`: the kind of the keys stays.
fn clear(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:SortedMap.clear";

    let parts = match map.write(ctx, name, 0) {
        Ok(parts) => parts,
        Err(e) => return Err(e),
    };

    match vec_at_mut(ctx, name, parts.keys) {
        Ok(keys) => *keys = Vec::new(),
        Err(e) => return Err(e),
    }

    match map_at_mut(ctx, name, parts.items) {
        Ok(items) => {
            *items = FireMap::new_empty();
            nil()
        }

        Err(e) => Err(e),
    }
}

/// `m.keys()`: a new vec, in order.
fn keys_of(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    let keys = match map.receiver_keys(ctx, "collections:SortedMap.keys") {
        Ok(keys) => keys.to_vec(),
        Err(e) => return Err(e),
    };

    Ok(vec_cell(ctx, keys))
}

/// `m.values()`: a new vec, in the order of the keys.
fn values(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:SortedMap.values";

    let parts = match map.read(ctx, name, 0) {
        Ok(parts) => parts,
        Err(e) => return Err(e),
    };

    let values = match (
        vec_at(ctx, name, parts.keys),
        map_at(ctx, name, parts.items),
    ) {
        (Ok(keys), Ok(items)) => keys
            .iter()
            .filter_map(|key| key_of(ctx, key.value()))
            .filter_map(|key| items.get(&key).cloned())
            .collect(),
        (Err(e), _) | (_, Err(e)) => return Err(e),
    };

    Ok(vec_cell(ctx, values))
}

/// `m.first_key()`: the smallest key, or `nil`.
fn first_key(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    match map.receiver_keys(ctx, "collections:SortedMap.first_key") {
        Ok(keys) => Ok(keys.first().cloned().unwrap_or_else(nil_cell)),
        Err(e) => Err(e),
    }
}

/// `m.last_key()`: the largest key, or `nil`.
fn last_key(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    match map.receiver_keys(ctx, "collections:SortedMap.last_key") {
        Ok(keys) => Ok(keys.last().cloned().unwrap_or_else(nil_cell)),
        Err(e) => Err(e),
    }
}

/// `m.range(from, to)`: the keys from `from` up to, but not including, `to`.
/// None if `from` is not before `to`.
fn range(
    ctx: &mut FireNativeFunctionCallContext,
    map: SortedMap,
) -> Result<FireBindedCell, FireError> {
    let name = "collections:SortedMap.range";

    let parts = match map.read(ctx, name, 2) {
        Ok(parts) => parts,
        Err(e) => return Err(e),
    };

    let from = match map.key_argument(ctx, name, parts.object, 1) {
        Ok(key) => key,
        Err(e) => return Err(e),
    };

    let to = match map.key_argument(ctx, name, parts.object, 2) {
        Ok(key) => key,
        Err(e) => return Err(e),
    };

    let keys = match vec_at(ctx, name, parts.keys) {
        Ok(keys) => {
            let start = keys.partition_point(|key| compare(ctx, key, &from).is_lt());
            let end = keys.partition_point(|key| compare(ctx, key, &to).is_lt());

            keys[start..end.max(start)].to_vec()
        }

        Err(e) => return Err(e),
    };

    Ok(vec_cell(ctx, keys))
}
