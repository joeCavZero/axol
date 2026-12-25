//! What the types of `collections` and `channels` share: objects of the std that
//! hold values of Fire in internal fields.

use fire::prelude::*;

use super::key_of;
use crate::standard::format::format_cells;
use crate::standard::utils::*;

/// The field of a type that says which one it is, for `format`.
const KIND_FIELD: &str = "__kind";

const STRING_METHOD: &str = "__string";

pub const DEQUE: &str = "collections:Deque";
pub const SET: &str = "collections:Set";
pub const PRIORITY_QUEUE: &str = "collections:PriorityQueue";
pub const SORTED_MAP: &str = "collections:SortedMap";
pub const CHANNEL: &str = "channels:Channel";

pub const ITEMS_FIELD: &str = "__items";
pub const HEAD_FIELD: &str = "__head";
pub const LEN_FIELD: &str = "__len";
pub const KEYS_FIELD: &str = "__keys";
pub const CLOSED_FIELD: &str = "__closed";

/// One of these types. It keeps the pooled names it needs, since finding one is
/// slow.
#[derive(Clone, Copy)]
pub struct AxolContainer {
    /// Its name with the module, for errors: `collections:Deque`.
    kind: &'static str,
    pub type_ptr: FireHeapPtr,
    type_field: FireNamePoolPtr,
}

impl AxolContainer {
    /// Exports the type `kind` from `module`, with these internal fields.
    pub fn new(
        fire: &mut FireEnv,
        module: &mut FireUnit,
        kind: &'static str,
        fields: &[&str],
    ) -> Self {
        let name = match kind.split_once(':') {
            Some((_, name)) => name,
            None => kind,
        };

        let type_ptr = new_type(fire, module, name, fields);

        let kind_field = fire.ensure_pooled_name_ptr(KIND_FIELD.to_string());
        let kind_ptr = fire.create_heap_value(FireValue::Box(FireBox::String(kind.to_string())));

        if let Ok(FireValue::Box(FireBox::Type(FireType::Custom(custom)))) =
            fire.modify_heap(type_ptr)
        {
            custom.fields.insert(
                kind_field,
                FireBinded::Immutable(FireCell::Reference(kind_ptr)),
            );
        }

        let container = Self {
            kind,
            type_ptr,
            type_field: fire.ensure_pooled_name_ptr(TYPE_FIELD.to_string()),
        };

        // `format` writes these objects without calling it. This is for who
        // calls it by name.
        add_method(fire, type_ptr, STRING_METHOD, move |ctx| {
            container.to_text(ctx)
        });

        container
    }

    fn to_text(self, ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
        let name = format!("{}.{STRING_METHOD}", self.kind);

        let object = match self.receiver(ctx, &name, 0) {
            Ok(object) => object,
            Err(e) => return Err(e),
        };

        match format_cells(ctx, &[FireCell::Reference(object)]) {
            Ok(text) => Ok(string_cell(ctx, text)),
            Err(e) => Err(e),
        }
    }

    /// Where the object `cell` refers to is, if it is of this type.
    pub fn object(
        self,
        ctx: &FireNativeFunctionCallContext,
        cell: &FireCell,
    ) -> Option<FireHeapPtr> {
        let FireCell::Reference(ptr) = deref_cell(ctx, cell) else {
            return None;
        };

        match field(ctx, ptr, self.type_field) {
            Some(FireCell::Reference(type_ptr)) if type_ptr == self.type_ptr => Some(ptr),
            _ => None,
        }
    }

    /// The object the method `name` was called on, with `args` arguments.
    pub fn receiver(
        self,
        ctx: &FireNativeFunctionCallContext,
        name: &str,
        args: usize,
    ) -> Result<FireHeapPtr, FireError> {
        match expect_method_args(ctx, name, args) {
            Ok(()) => self.receiver_with_any_args(ctx, name),
            Err(e) => Err(e),
        }
    }

    /// `receiver` for a method that checks the number of arguments itself.
    pub fn receiver_with_any_args(
        self,
        ctx: &FireNativeFunctionCallContext,
        name: &str,
    ) -> Result<FireHeapPtr, FireError> {
        match self.object(ctx, &arg(ctx, 0)) {
            Some(object) => Ok(object),
            None => Err(fail(format!("{name}() must be called on a {}", self.kind))),
        }
    }

    /// `receiver` for a method that changes the object, which can't be frozen.
    pub fn receiver_mut(
        self,
        ctx: &FireNativeFunctionCallContext,
        name: &str,
        args: usize,
    ) -> Result<FireHeapPtr, FireError> {
        let object = match self.receiver(ctx, name, args) {
            Ok(object) => object,
            Err(e) => return Err(e),
        };

        if ctx.env().is_frozen(&FireCell::Reference(object)) {
            let what = match self.kind {
                DEQUE => "deque",
                SET => "set",
                PRIORITY_QUEUE => "priority queue",
                SORTED_MAP => "sorted map",
                _ => "channel",
            };

            return Err(fail(format!("{name}() called on a frozen {what}")));
        }

        Ok(object)
    }
}

// ======================
// Internal fields
// ======================

/// The error of an object whose internal fields are not what they should be:
/// a program can write them, or make the object itself with `T:{}`.
pub fn damaged(name: &str) -> FireError {
    fail(format!(
        "{name}() called on an object that its module did not make, or whose internal fields were changed"
    ))
}

/// What is in a field of the object at `object`.
pub fn field(
    ctx: &FireNativeFunctionCallContext,
    object: FireHeapPtr,
    name: FireNamePoolPtr,
) -> Option<FireCell> {
    match ctx.get_value(object) {
        Some(FireValue::Box(FireBox::Object(object))) => object
            .fields
            .get(&name)
            .map(|value| deref_cell(ctx, value.value())),
        _ => None,
    }
}

pub fn set_field(
    ctx: &mut FireNativeFunctionCallContext,
    object: FireHeapPtr,
    name: FireNamePoolPtr,
    value: FireBindedCell,
) -> Result<(), FireError> {
    match ctx.get_value_mut(object) {
        Ok(FireValue::Box(FireBox::Object(object))) => {
            object.fields.insert(name, value);
            Ok(())
        }

        Ok(_) => Err(FireError::ExpectedObject),
        Err(e) => Err(e),
    }
}

/// Where the vector or map in a field is.
pub fn reference_field(
    ctx: &FireNativeFunctionCallContext,
    method: &str,
    object: FireHeapPtr,
    name: FireNamePoolPtr,
) -> Result<FireHeapPtr, FireError> {
    match field(ctx, object, name) {
        Some(FireCell::Reference(ptr)) => Ok(ptr),
        _ => Err(damaged(method)),
    }
}

/// A size or a counter in a field.
pub fn number_field(
    ctx: &FireNativeFunctionCallContext,
    method: &str,
    object: FireHeapPtr,
    name: FireNamePoolPtr,
) -> Result<usize, FireError> {
    match field(ctx, object, name) {
        Some(FireCell::Int(value)) => match usize::try_from(value) {
            Ok(value) => Ok(value),
            Err(_) => Err(damaged(method)),
        },

        _ => Err(damaged(method)),
    }
}

/// The items of the vector at `ptr`.
pub fn vec_at<'a>(
    ctx: &'a FireNativeFunctionCallContext,
    method: &str,
    ptr: FireHeapPtr,
) -> Result<&'a [FireBindedCell], FireError> {
    match ctx.get_value(ptr) {
        Some(FireValue::Box(FireBox::Vector(vector))) => Ok(&vector.values),
        _ => Err(damaged(method)),
    }
}

pub fn vec_at_mut<'a>(
    ctx: &'a mut FireNativeFunctionCallContext,
    method: &str,
    ptr: FireHeapPtr,
) -> Result<&'a mut Vec<FireBindedCell>, FireError> {
    match ctx.get_value_mut(ptr) {
        Ok(FireValue::Box(FireBox::Vector(vector))) => Ok(&mut vector.values),
        Ok(_) => Err(damaged(method)),
        Err(e) => Err(e),
    }
}

/// The map at `ptr`.
pub fn map_at<'a>(
    ctx: &'a FireNativeFunctionCallContext,
    method: &str,
    ptr: FireHeapPtr,
) -> Result<&'a FireMap, FireError> {
    match ctx.get_value(ptr) {
        Some(FireValue::Box(FireBox::Map(map))) => Ok(map),
        _ => Err(damaged(method)),
    }
}

pub fn map_at_mut<'a>(
    ctx: &'a mut FireNativeFunctionCallContext,
    method: &str,
    ptr: FireHeapPtr,
) -> Result<&'a mut FireMap, FireError> {
    match ctx.get_value_mut(ptr) {
        Ok(FireValue::Box(FireBox::Map(map))) => Ok(map),
        Ok(_) => Err(damaged(method)),
        Err(e) => Err(e),
    }
}

// ======================
// Printing
// ======================

/// How `format` writes one of these objects: `start`, each item (its text, its
/// value, or both with a `=` between them) and `end`.
pub struct AxolShown {
    pub start: String,
    pub items: Vec<(Option<String>, Option<FireCell>)>,
    pub end: &'static str,
}

/// `None` if `object` is not of these types, or has a `__string` of its own.
/// Internal fields that are not what they should be count as empty.
pub fn shown(ctx: &mut FireNativeFunctionCallContext, object: &FireObject) -> Option<AxolShown> {
    let mut name = |name: &str| ctx.env_mut().ensure_pooled_name_ptr(name.to_string());

    let kind_field = name(KIND_FIELD);

    if !object.fields.contains_key(&kind_field) {
        return None;
    }

    let [string, of_type, items, keys, head, len, closed] = [
        STRING_METHOD,
        TYPE_FIELD,
        ITEMS_FIELD,
        KEYS_FIELD,
        HEAD_FIELD,
        LEN_FIELD,
        CLOSED_FIELD,
    ]
    .map(name);

    let ctx = &*ctx;

    let get = |name| {
        object
            .fields
            .get(&name)
            .map(|cell| deref_cell(ctx, cell.value()))
    };

    let Some(FireCell::Reference(type_ptr)) = get(of_type) else {
        return None;
    };

    let Some(FireValue::Box(FireBox::Type(FireType::Custom(custom)))) = ctx.get_value(type_ptr)
    else {
        return None;
    };

    let kind = string_of(ctx, custom.fields.get(&kind_field)?.value())?;
    let native = deref_cell(ctx, custom.fields.get(&string)?.value());

    match (get(string)?, native) {
        (FireCell::Reference(own), FireCell::Reference(native)) if own == native => {}
        _ => return None,
    }

    let vec = |name| match get(name) {
        Some(FireCell::Reference(ptr)) => vec_at(ctx, "", ptr).unwrap_or_default(),
        _ => &[],
    };

    let map = |name| match get(name) {
        Some(FireCell::Reference(ptr)) => map_at(ctx, "", ptr).ok(),
        _ => None,
    };

    let number = |name| match get(name) {
        Some(FireCell::Int(value)) => usize::try_from(value).unwrap_or(0),
        _ => 0,
    };

    match kind.as_str() {
        DEQUE => {
            let slots = vec(items);
            let head = number(head);

            Some(AxolShown {
                start: format!("{kind} ["),
                items: (0..number(len).min(slots.len()))
                    .map(|index| &slots[(head % slots.len() + index) % slots.len()])
                    .map(|item| (None, Some(item.value().clone())))
                    .collect(),
                end: "]",
            })
        }

        SET => Some(AxolShown {
            start: format!("{kind} ["),
            items: map(items)
                .into_iter()
                .flat_map(|items| items.keys())
                .map(|key| (Some(plain_key(key)), None))
                .collect(),
            end: "]",
        }),

        SORTED_MAP => {
            let values = map(items);

            Some(AxolShown {
                start: format!("{kind} {{"),
                items: vec(keys)
                    .iter()
                    .filter_map(|key| key_of(ctx, key.value()))
                    .map(|key| {
                        let value = match values.and_then(|values| values.get(&key)) {
                            Some(value) => value.value().clone(),
                            None => FireCell::Nil,
                        };

                        (Some(key.describe()), Some(value))
                    })
                    .collect(),
                end: "}",
            })
        }

        PRIORITY_QUEUE => {
            let count = vec(items).len();
            let noun = if count == 1 { "item" } else { "items" };

            Some(AxolShown {
                start: format!("{kind} ({count} {noun}"),
                items: Vec::new(),
                end: ")",
            })
        }

        CHANNEL => {
            let state = match get(closed) {
                Some(FireCell::Bool(true)) => "closed",
                _ => "open",
            };

            Some(AxolShown {
                start: format!("{kind} ({} waiting, {state}", number(len)),
                items: Vec::new(),
                end: ")",
            })
        }

        _ => None,
    }
}

/// `key` as a value prints inside a vector: `2u` is `2`.
fn plain_key(key: &FireMapKey) -> String {
    match key {
        FireMapKey::Uint(value) => value.to_string(),
        FireMapKey::Byte(value) => value.to_string(),
        other => other.describe(),
    }
}
