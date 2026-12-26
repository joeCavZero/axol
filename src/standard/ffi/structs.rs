//! `ffi:Struct`: the layout of a C struct tied to a Fire type.
//!
//! A layout is made once, by `ffi:struct`, and kept for the whole run: what it
//! needs from Fire (the type and the names of the fields) is resolved there,
//! so passing a struct only follows pointers.

use std::cell::RefCell;
use std::rc::Rc;

use fire::prelude::*;

use super::abi::{AbiType, Leaf, MAX_LEAVES_SIZE};
use super::*;

/// The largest struct, 1 GB: its size never overflows.
const MAX_SIZE: usize = 1 << 30;

/// A type that a value can have in C: what `sizeof`, `read` and `write` take.
#[derive(Debug, Clone)]
pub enum ValueType {
    Scalar(CType),
    Struct(Rc<StructLayout>),
}

impl ValueType {
    /// `None` for `void`.
    pub fn abi(&self) -> Option<AbiType> {
        match self {
            Self::Scalar(ctype) => ctype.size().map(|size| AbiType::Scalar {
                class: ctype.class(),
                size,
            }),

            Self::Struct(layout) => Some(AbiType::Struct {
                size: layout.size,
                leaves: layout.leaves.clone(),
            }),
        }
    }
}

#[derive(Debug)]
pub struct StructLayout {
    /// The Fire type. Pinned.
    type_ptr: FireHeapPtr,

    /// The pooled name `__type`.
    type_field: FireNamePoolPtr,

    /// What the objects of the type have in `__type`, if it declares one.
    /// Pinned.
    declared_type: Option<FireHeapPtr>,

    fields: Vec<Field>,
    pub size: usize,
    align: usize,

    /// The scalars inside, if they matter to how it is passed.
    leaves: Vec<Leaf>,
}

#[derive(Debug)]
struct Field {
    name: String,
    name_ptr: FireNamePoolPtr,
    of: FieldType,

    /// The size of one item.
    size: usize,

    /// How many items an array has. `None` if it is not one.
    count: Option<usize>,
    offset: usize,
}

#[derive(Debug)]
enum FieldType {
    Scalar(CType),
    Struct(Rc<StructLayout>),
}

thread_local! {
    /// Every layout, by the id in its `ffi:Struct`.
    static LAYOUTS: RefCell<Vec<Rc<StructLayout>>> = const { RefCell::new(Vec::new()) };
}

/// The layout of the id of a `ffi:Struct`.
pub fn layout_of(id: u64) -> Option<Rc<StructLayout>> {
    LAYOUTS.with(|layouts| layouts.borrow().get(id as usize).cloned())
}

// ======================
// Making a layout
// ======================

/// `ffi:struct(T, fields)`: a `ffi:Struct`.
pub fn new_struct(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "ffi:struct";

    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let type_ptr = match arg(ctx, 0) {
        FireCell::Reference(ptr)
            if matches!(
                ctx.get_value(ptr),
                Some(FireValue::Box(FireBox::Type(FireType::Custom(_))))
            ) =>
        {
            ptr
        }

        _ => return Err(arg_error(ctx, name, 0, "a type declared with 'type'")),
    };

    let items = match arg_vec(ctx, name, 1) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    let layout = match StructLayout::new(ctx, types, type_ptr, &items) {
        Ok(layout) => layout,
        Err(problem) => return Err(fail(format!("{name}() {problem}"))),
    };

    // Results are made from the type, even if the program no longer has it.
    let pinned = ctx.env_mut().pinned_mut();
    pinned.insert(type_ptr);
    pinned.extend(layout.declared_type);

    let id = LAYOUTS.with(|layouts| {
        let mut layouts = layouts.borrow_mut();
        layouts.push(Rc::new(layout));
        layouts.len() - 1
    });

    new_handle_object(ctx, types.structure, id as u64, vec![])
}

impl StructLayout {
    fn new(
        ctx: &mut FireNativeFunctionCallContext,
        types: Types,
        type_ptr: FireHeapPtr,
        items: &[FireBindedCell],
    ) -> Result<Self, String> {
        if items.is_empty() {
            return Err("a struct needs at least one field".to_string());
        }

        let type_field = ctx.env_mut().ensure_pooled_name_ptr(TYPE_FIELD.to_string());

        let mut layout = Self {
            type_ptr,
            type_field,
            declared_type: None,
            fields: Vec::with_capacity(items.len()),
            size: 0,
            align: 1,
            leaves: Vec::new(),
        };

        if let Some(FireValue::Box(FireBox::Type(FireType::Custom(custom)))) =
            ctx.get_value(type_ptr)
        {
            layout.declared_type = reference_in(ctx, custom.fields.get(&type_field));
        }

        for (index, item) in items.iter().enumerate() {
            match layout.add_field(ctx, types, index, item) {
                Ok(()) => {}
                Err(problem) => return Err(problem),
            }
        }

        layout.size = layout.size.next_multiple_of(layout.align);

        if layout.size <= MAX_LEAVES_SIZE {
            layout.leaves = layout.fields.iter().flat_map(Field::leaves).collect();
        }

        Ok(layout)
    }

    /// Puts the field `item`, `[name, type]` or `[name, type, n]`, after the
    /// others.
    fn add_field(
        &mut self,
        ctx: &mut FireNativeFunctionCallContext,
        types: Types,
        index: usize,
        item: &FireBindedCell,
    ) -> Result<(), String> {
        let wrong = || format!("field {index} must be [name, type] or [name, type, n]");

        let parts = match vec_of(ctx, item.value()) {
            Some(parts) if matches!(parts.len(), 2 | 3) => parts.clone(),
            _ => return Err(wrong()),
        };

        let name = match string_of(ctx, parts[0].value()) {
            Some(name) => name,
            None => return Err(wrong()),
        };

        if self.fields.iter().any(|field| field.name == name) {
            return Err(format!("field '{name}' is repeated"));
        }

        let name_ptr = ctx.env_mut().ensure_pooled_name_ptr(name.clone());

        match self.check_declared(ctx, &name, name_ptr) {
            Ok(()) => {}
            Err(problem) => return Err(problem),
        }

        let of = match param_type(ctx, types, parts[1].value()) {
            Ok(ParamType::Value(ValueType::Scalar(CType::CStr))) => {
                return Err(format!(
                    "field '{name}': a struct cannot have a \"cstr\": use \"ptr\""
                ));
            }

            Ok(ParamType::Value(ValueType::Scalar(ctype))) => FieldType::Scalar(ctype),
            Ok(ParamType::Value(ValueType::Struct(layout))) => FieldType::Struct(layout),

            Ok(ParamType::Reference(_)) => {
                return Err(format!(
                    "field '{name}': a by_ref() type is only for the parameters of bind: use \"ptr\""
                ));
            }

            Err(problem) => return Err(format!("field '{name}': {problem}")),
        };

        let (size, align) = match &of {
            // A scalar is aligned to its size on every supported target.
            FieldType::Scalar(ctype) => match ctype.size() {
                Some(size) => (size, size),
                None => return Err(format!("field '{name}': a struct cannot have a \"void\"")),
            },

            FieldType::Struct(layout) => (layout.size, layout.align),
        };

        let count = match parts.get(2) {
            None => None,

            Some(count) => match deref_cell(ctx, count.value()) {
                FireCell::Int(count) if count >= 1 => Some(count as usize),

                FireCell::Int(count) => {
                    return Err(format!(
                        "field '{name}': an array needs at least 1 item, got {count}"
                    ));
                }

                other => {
                    return Err(format!(
                        "field '{name}': the size of an array must be an int, got {}",
                        kind_name(ctx, &other)
                    ));
                }
            },
        };

        let offset = self.size.next_multiple_of(align);

        let end = size
            .checked_mul(count.unwrap_or(1))
            .and_then(|size| size.checked_add(offset));

        self.size = match end {
            Some(end) if end <= MAX_SIZE => end,
            _ => {
                return Err(format!(
                    "field '{name}': the struct has more than {MAX_SIZE} bytes"
                ));
            }
        };

        self.align = self.align.max(align);

        self.fields.push(Field {
            name,
            name_ptr,
            of,
            size,
            count,
            offset,
        });

        Ok(())
    }

    /// Fails if the type has no field `name` that a call can set. Its methods
    /// are not fields, and neither is `__type`.
    fn check_declared(
        &self,
        ctx: &FireNativeFunctionCallContext,
        name: &str,
        name_ptr: FireNamePoolPtr,
    ) -> Result<(), String> {
        let declared = match ctx.get_value(self.type_ptr) {
            Some(FireValue::Box(FireBox::Type(FireType::Custom(custom)))) => {
                custom.fields.get(&name_ptr)
            }

            _ => None,
        };

        let is_method = reference_in(ctx, declared).is_some_and(|ptr| {
            matches!(
                ctx.get_value(ptr),
                Some(FireValue::Box(FireBox::Function(_)))
            )
        });

        match declared {
            Some(FireBinded::Mutable(_)) if !is_method && name != TYPE_FIELD => Ok(()),

            Some(FireBinded::Immutable(_)) if !is_method && name != TYPE_FIELD => Err(format!(
                "field '{name}' is const in the type: declare it with 'var'"
            )),

            _ => Err(format!("the type does not declare a field '{name}'")),
        }
    }
}

impl Field {
    /// Where its items start in the struct. One, if it is not an array.
    fn offsets(&self) -> impl Iterator<Item = usize> {
        (0..self.count.unwrap_or(1)).map(|at| self.offset + at * self.size)
    }

    fn leaves(&self) -> Vec<Leaf> {
        let of_item = match &self.of {
            FieldType::Scalar(ctype) => vec![Leaf {
                offset: 0,
                class: ctype.class(),
            }],

            FieldType::Struct(layout) => layout.leaves.clone(),
        };

        self.offsets()
            .flat_map(|start| {
                of_item.iter().map(move |leaf| Leaf {
                    offset: start + leaf.offset,
                    class: leaf.class,
                })
            })
            .collect()
    }
}

/// What `value` refers to, if it is a reference.
fn reference_in(
    ctx: &FireNativeFunctionCallContext,
    value: Option<&FireBindedCell>,
) -> Option<FireHeapPtr> {
    match deref_cell(ctx, value?.value()) {
        FireCell::Reference(ptr) => Some(ptr),
        _ => None,
    }
}

fn vec_of<'a>(
    ctx: &'a FireNativeFunctionCallContext,
    cell: &FireCell,
) -> Option<&'a Vec<FireBindedCell>> {
    match deref_cell(ctx, cell) {
        FireCell::Reference(ptr) => match ctx.get_value(ptr) {
            Some(FireValue::Box(FireBox::Vector(vector))) => Some(&vector.values),
            _ => None,
        },

        _ => None,
    }
}

// ======================
// From Fire to C
// ======================

/// Why a value cannot be a struct: `at` is the field, as `target.x` or
/// `params[2]`, or empty for the value itself.
struct Problem {
    at: String,
    text: String,
}

impl Problem {
    fn new(text: impl Into<String>) -> Self {
        Self {
            at: String::new(),
            text: text.into(),
        }
    }

    /// The same problem, seen from outside of `field`.
    fn inside(self, field: &Field, item: usize) -> Self {
        let mut at = field.name.clone();

        if field.count.is_some() {
            at.push_str(&format!("[{item}]"));
        }

        if !self.at.is_empty() {
            at.push('.');
            at.push_str(&self.at);
        }

        Self { at, ..self }
    }

    /// A problem of the whole `field`, not of an item of its array.
    fn inside_name(self, field: &Field) -> Self {
        Self {
            at: field.name.clone(),
            ..self
        }
    }

    fn message(self) -> String {
        if self.at.is_empty() {
            self.text
        } else {
            format!("field '{}': {}", self.at, self.text)
        }
    }
}

/// Writes the object `cell` at `to`, which must have zeros: the padding is
/// left as it is. With `changes`, everything that C may change must not be
/// frozen.
///
/// Safety: `to` must have room for the struct.
pub unsafe fn write_object(
    ctx: &FireNativeFunctionCallContext,
    layout: &StructLayout,
    cell: &FireCell,
    to: *mut u8,
    changes: bool,
) -> Result<(), String> {
    // SAFETY: the caller guarantees the room.
    unsafe { write_fields(ctx, layout, cell, to, changes) }.map_err(Problem::message)
}

/// Safety: the one of `write_object`.
unsafe fn write_fields(
    ctx: &FireNativeFunctionCallContext,
    layout: &StructLayout,
    cell: &FireCell,
    to: *mut u8,
    changes: bool,
) -> Result<(), Problem> {
    let object = match deref_cell(ctx, cell) {
        FireCell::Reference(ptr) => match ctx.get_value(ptr) {
            Some(FireValue::Box(FireBox::Object(object))) => Some(object),
            _ => None,
        },

        _ => None,
    };

    let object = match object {
        Some(object) => object,

        None => {
            return Err(Problem::new(format!(
                "expected an object of the type of the struct, got {}",
                kind_name(ctx, cell)
            )));
        }
    };

    if reference_in(ctx, object.fields.get(&layout.type_field)) != layout.declared_type {
        return Err(Problem::new(
            "expected an object of the type of the struct, got one of another type",
        ));
    }

    if changes && ctx.env().is_frozen(cell) {
        return Err(Problem::new("the object is frozen, and C may change it"));
    }

    for field in &layout.fields {
        let value = match object.fields.get(&field.name_ptr) {
            Some(value) => value.value(),
            None => return Err(Problem::new("the object does not have it").inside_name(field)),
        };

        let Some(count) = field.count else {
            // SAFETY: the field is inside the struct.
            match unsafe { write_item(ctx, field, value, to.add(field.offset), changes) } {
                Ok(()) => continue,
                Err(problem) => return Err(problem.inside(field, 0)),
            }
        };

        let items = match vec_of(ctx, value) {
            Some(items) if items.len() == count => items,

            Some(items) => {
                return Err(Problem::new(format!(
                    "expected a vec of {count} items, got {}",
                    items.len()
                ))
                .inside_name(field));
            }

            None => {
                return Err(Problem::new(format!(
                    "expected a vec of {count} items, got {}",
                    kind_name(ctx, value)
                ))
                .inside_name(field));
            }
        };

        if changes && ctx.env().is_frozen(value) {
            return Err(Problem::new("the vec is frozen, and C may change it").inside_name(field));
        }

        for (index, (item, offset)) in items.iter().zip(field.offsets()).enumerate() {
            // SAFETY: every item is inside the struct.
            match unsafe { write_item(ctx, field, item.value(), to.add(offset), changes) } {
                Ok(()) => {}
                Err(problem) => return Err(problem.inside(field, index)),
            }
        }
    }

    Ok(())
}

/// Safety: `to` must have room for an item of `field`.
unsafe fn write_item(
    ctx: &FireNativeFunctionCallContext,
    field: &Field,
    cell: &FireCell,
    to: *mut u8,
    changes: bool,
) -> Result<(), Problem> {
    // SAFETY: the caller guarantees the room.
    unsafe {
        match &field.of {
            FieldType::Struct(layout) => write_fields(ctx, layout, cell, to, changes),

            FieldType::Scalar(ctype) => cell_to_ffi(ctx, cell)
                .and_then(|value| write_value(to as usize, *ctype, &value))
                .map_err(Problem::new),
        }
    }
}

// ======================
// From C to Fire
// ======================

/// A new object of the type of the struct, with what is at `from`. Its
/// constructor does not run.
///
/// Safety: `from` must hold the struct.
pub unsafe fn read_object(
    ctx: &mut FireNativeFunctionCallContext,
    layout: &StructLayout,
    from: *const u8,
) -> Result<FireBindedCell, FireError> {
    let mut fields = Vec::with_capacity(layout.fields.len());

    for field in &layout.fields {
        let value = if field.count.is_none() {
            // SAFETY: the field is inside the struct.
            match unsafe { read_item(ctx, field, from.add(field.offset)) } {
                Ok(value) => value,
                Err(e) => return Err(e),
            }
        } else {
            let mut items = Vec::new();

            for offset in field.offsets() {
                // SAFETY: every item is inside the struct.
                match unsafe { read_item(ctx, field, from.add(offset)) } {
                    Ok(item) => items.push(item),
                    Err(e) => return Err(e),
                }
            }

            vec_cell(ctx, items)
        };

        fields.push((field.name_ptr, value));
    }

    new_object_of(ctx, layout.type_ptr, fields)
}

/// Safety: `from` must hold an item of `field`.
unsafe fn read_item(
    ctx: &mut FireNativeFunctionCallContext,
    field: &Field,
    from: *const u8,
) -> Result<FireBindedCell, FireError> {
    // SAFETY: the caller guarantees what is there.
    unsafe {
        match &field.of {
            FieldType::Struct(layout) => read_object(ctx, layout, from),

            FieldType::Scalar(ctype) => match read_value(from as usize, *ctype) {
                Ok(value) => Ok(ffi_to_cell(ctx, value)),
                Err(problem) => Err(fail(problem)),
            },
        }
    }
}

/// Writes what is at `from` in the object `cell`, which `write_object`
/// accepted with `changes`. The objects and vecs inside are kept, and what
/// they have is what changes.
///
/// Safety: `from` must hold the struct.
pub unsafe fn update_object(
    ctx: &mut FireNativeFunctionCallContext,
    layout: &StructLayout,
    cell: &FireCell,
    from: *const u8,
) -> Result<(), FireError> {
    let object_ptr = match deref_cell(ctx, cell) {
        FireCell::Reference(ptr) => ptr,
        _ => return Err(FireError::ExpectedObject),
    };

    for field in &layout.fields {
        // SAFETY: the field is inside the struct.
        let start = unsafe { from.add(field.offset) };

        if field.count.is_none()
            && let FieldType::Scalar(_) = field.of
        {
            // SAFETY: the same.
            let value = match unsafe { read_item(ctx, field, start) } {
                Ok(value) => value,
                Err(e) => return Err(e),
            };

            match ctx.get_value_mut(object_ptr) {
                Ok(FireValue::Box(FireBox::Object(object))) => {
                    object.fields.insert(field.name_ptr, value);
                }

                Ok(_) => return Err(FireError::ExpectedObject),
                Err(e) => return Err(e),
            }

            continue;
        }

        let value = match ctx.get_value(object_ptr) {
            Some(FireValue::Box(FireBox::Object(object))) => object
                .fields
                .get(&field.name_ptr)
                .map(|value| deref_cell(ctx, value.value())),

            _ => None,
        };

        let value = match value {
            Some(value) => value,
            None => return Err(FireError::ExpectedObject),
        };

        // SAFETY: the field, with every item, is inside the struct.
        let updated = unsafe {
            match &field.of {
                FieldType::Struct(layout) if field.count.is_none() => {
                    update_object(ctx, layout, &value, start)
                }

                _ => update_items(ctx, field, &value, from),
            }
        };

        match updated {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    Ok(())
}

/// `update_object` for the vec of a field that is an array.
///
/// Safety: `from` must hold the struct of `field`.
unsafe fn update_items(
    ctx: &mut FireNativeFunctionCallContext,
    field: &Field,
    vec: &FireCell,
    from: *const u8,
) -> Result<(), FireError> {
    let vec_ptr = match vec {
        FireCell::Reference(ptr) => *ptr,
        _ => return Err(FireError::ExpectedReference),
    };

    if let FieldType::Struct(layout) = &field.of {
        let items = match vec_of(ctx, vec) {
            Some(items) => items.clone(),
            None => return Err(FireError::ExpectedReference),
        };

        for (item, offset) in items.iter().zip(field.offsets()) {
            // SAFETY: every item is inside the struct.
            match unsafe { update_object(ctx, layout, item.value(), from.add(offset)) } {
                Ok(()) => {}
                Err(e) => return Err(e),
            }
        }

        return Ok(());
    }

    let mut values = Vec::new();

    for offset in field.offsets() {
        // SAFETY: the same.
        match unsafe { read_item(ctx, field, from.add(offset)) } {
            Ok(value) => values.push(value),
            Err(e) => return Err(e),
        }
    }

    match ctx.get_value_mut(vec_ptr) {
        Ok(FireValue::Box(FireBox::Vector(vector))) => {
            vector.values = values;
            Ok(())
        }

        Ok(_) => Err(FireError::ExpectedReference),
        Err(e) => Err(e),
    }
}

// ======================
// ffi:Struct methods
// ======================

/// The layout of the `ffi:Struct` that a method is called on, and its id.
fn receiver(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    name: &str,
    arity: usize,
) -> Result<(u64, Rc<StructLayout>), FireError> {
    match expect_method_args(ctx, name, arity) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let id = match receiver_handle_id(ctx, name, "ffi:Struct", types.structure) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    match layout_of(id) {
        Some(layout) => Ok((id, layout)),
        None => Err(fail(format!("{name}() called on an unknown struct"))),
    }
}

/// `s.size()`: the size of the struct in bytes.
pub fn struct_size(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    match receiver(ctx, types, "ffi:Struct.size", 0) {
        Ok((_, layout)) => Ok(int_cell(usize_to_int(layout.size))),
        Err(e) => Err(e),
    }
}

/// `s.offset(name)`: where a field starts, in bytes.
pub fn struct_offset(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "ffi:Struct.offset";

    let layout = match receiver(ctx, types, name, 1) {
        Ok((_, layout)) => layout,
        Err(e) => return Err(e),
    };

    let field_name = match arg_string(ctx, name, 1) {
        Ok(field_name) => field_name,
        Err(e) => return Err(e),
    };

    match layout.fields.iter().find(|field| field.name == field_name) {
        Some(field) => Ok(int_cell(usize_to_int(field.offset))),
        None => Err(fail(format!(
            "{name}() the struct has no field '{field_name}'"
        ))),
    }
}

/// `s.by_ref()`: the type of a parameter that is a pointer to the struct.
pub fn struct_by_ref(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    match receiver(ctx, types, "ffi:Struct.by_ref", 0) {
        Ok((id, _)) => new_handle_object(ctx, types.reference, id, vec![]),
        Err(e) => Err(e),
    }
}
