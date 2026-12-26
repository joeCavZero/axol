//! Helpers shared by the std modules: argument checks and reading, building
//! result values, exported types and handle registries.
//!
//! Every helper that can fail takes the name of the function it serves
//! (`"math:sqrt"`, `"fs:File.read_line"`) and puts it in its error, so an
//! error always says which call failed (see `docs/std/README.md`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use fire::prelude::*;

pub type AxolNativeFunction =
    fn(&mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError>;

/// The error of a std call: `message` should start with `<name>() `.
pub fn fail(message: impl Into<String>) -> FireError {
    FireError::CannotCallValue(message.into())
}

/// How many calls from native code into Fire functions may be waiting at once
/// (`v.filter(f)` whose `f` builds a `T(...)` whose `__new` prints a value
/// with `__string`, and so on). Each level uses the native stack, which would
/// otherwise overflow and abort the process. Fire's own limit does not see it.
const MAX_NATIVE_CALLS: usize = 100;

thread_local! {
    static NATIVE_CALLS: Cell<usize> = const { Cell::new(0) };
}

/// Calls a Fire function from native code and runs it to its end. Every such
/// call must be made here: past `MAX_NATIVE_CALLS` of them, of any kind, it is
/// a `StackOverflow`, which a `try` catches.
pub fn call_function(
    ctx: &mut FireNativeFunctionCallContext,
    unit: &FireUnit,
    function: FireBindedCell,
    args: Vec<FireBindedCell>,
) -> Result<FireBindedCell, FireError> {
    let calls = NATIVE_CALLS.get();

    if calls >= MAX_NATIVE_CALLS {
        return Err(FireError::StackOverflow);
    }

    let thread = ctx.thread();

    NATIVE_CALLS.set(calls + 1);

    let result = call_function_sync(ctx.env_mut(), thread, unit, function, args);

    NATIVE_CALLS.set(calls);

    result.map_err(trim_positions)
}

/// How many positions an error may carry when it leaves native code: more
/// than `MAX_NATIVE_CALLS` calls that call themselves give (two for each).
const MAX_POSITIONS: usize = 300;

/// `error` without its outermost positions past `MAX_POSITIONS`. Fire adds up
/// to 50 at each native call or `join` an error goes through, one inside the
/// other: with thousands of them, only copying the error would overflow the
/// native stack.
pub fn trim_positions(mut error: FireError) -> FireError {
    let mut positions = 0;
    let mut inner = Some(&error);

    while let Some(current) = inner {
        inner = match current {
            FireError::PositionedError { error, .. } => {
                positions += 1;
                Some(error)
            }

            // The first error is the cause; the others only add context.
            FireError::Stack(errors) => errors.first(),
            _ => None,
        };
    }

    while positions > MAX_POSITIONS {
        error = match error {
            FireError::PositionedError { error, .. } => {
                positions -= 1;
                *error
            }

            FireError::Stack(errors) => match errors.into_iter().next() {
                Some(error) => error,
                None => return FireError::Stack(Vec::new()),
            },

            other => return other,
        };
    }

    error
}

/// Registers each function as an immutable global of `module`.
pub fn register_functions(
    fire: &mut FireEnv,
    module: &mut FireUnit,
    functions: &[(&str, AxolNativeFunction)],
) -> Result<(), FireError> {
    for (name, function) in functions {
        match module.register_immutable_native_function(fire, name, *function) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    Ok(())
}

/// Registers `value` as an immutable global of `module`.
pub fn register_constant(
    fire: &mut FireEnv,
    module: &mut FireUnit,
    name: &str,
    value: FireValue,
) -> Result<(), FireError> {
    module.register_immutable_global(fire, name, value)
}

// ======================
// Arity
// ======================

fn arguments(n: usize) -> &'static str {
    if n == 1 { "argument" } else { "arguments" }
}

/// Fails with `<name>() takes no arguments` when the call got any argument.
pub fn expect_no_args(ctx: &FireNativeFunctionCallContext, name: &str) -> Result<(), FireError> {
    if ctx.args_len() == 0 {
        Ok(())
    } else {
        Err(fail(format!("{name}() takes no arguments")))
    }
}

/// Fails with `<name>() expected N arguments, got M`.
pub fn expect_args(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    n: usize,
) -> Result<(), FireError> {
    let got = ctx.args_len();

    if got == n {
        Ok(())
    } else if n == 0 {
        expect_no_args(ctx, name)
    } else {
        Err(fail(format!(
            "{name}() expected {n} {}, got {got}",
            arguments(n)
        )))
    }
}

/// Fails with `<name>() expected MIN to MAX arguments, got M`.
pub fn expect_args_range(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    min: usize,
    max: usize,
) -> Result<(), FireError> {
    let got = ctx.args_len();

    if got >= min && got <= max {
        Ok(())
    } else {
        Err(fail(format!(
            "{name}() expected {min} to {max} arguments, got {got}"
        )))
    }
}

/// Fails with `<name>() expected at least MIN arguments, got M`.
pub fn expect_args_at_least(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    min: usize,
) -> Result<(), FireError> {
    let got = ctx.args_len();

    if got >= min {
        Ok(())
    } else {
        Err(fail(format!(
            "{name}() expected at least {min} {}, got {got}",
            arguments(min)
        )))
    }
}

/// The arity check of a method: `n` counts the arguments after the object
/// the method is called on (argument 0).
pub fn expect_method_args(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    n: usize,
) -> Result<(), FireError> {
    let got = ctx.args_len().saturating_sub(1);

    if got == n {
        Ok(())
    } else if n == 0 {
        Err(fail(format!("{name}() takes no arguments")))
    } else {
        Err(fail(format!(
            "{name}() expected {n} {}, got {got}",
            arguments(n)
        )))
    }
}

/// `expect_method_args` for a method that also passes arguments on.
pub fn expect_method_args_at_least(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    min: usize,
) -> Result<(), FireError> {
    let got = ctx.args_len().saturating_sub(1);

    if got >= min {
        Ok(())
    } else {
        Err(fail(format!(
            "{name}() expected at least {min} {}, got {got}",
            arguments(min)
        )))
    }
}

/// `expect_method_args` for a range of argument counts.
pub fn expect_method_args_range(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    min: usize,
    max: usize,
) -> Result<(), FireError> {
    let got = ctx.args_len().saturating_sub(1);

    if got >= min && got <= max {
        Ok(())
    } else {
        Err(fail(format!(
            "{name}() expected {min} to {max} arguments, got {got}"
        )))
    }
}

// ======================
// Reading arguments
// ======================

/// The cell of argument `index` (0-based), with references to plain cells
/// followed. A missing argument reads as `nil`.
pub fn arg(ctx: &FireNativeFunctionCallContext, index: usize) -> FireCell {
    match ctx.get_arg_cell(index) {
        Some(cell) => deref_cell(ctx, cell.value()),
        None => FireCell::Nil,
    }
}

/// Follows references to heap cells (`FireValue::Cell`); references to boxes
/// (strings, vectors, ...) are returned as they are.
pub fn deref_cell(ctx: &FireNativeFunctionCallContext, cell: &FireCell) -> FireCell {
    let mut current = cell.clone();

    // A heap cell can hold another reference; the bound only guards against
    // a cycle.
    for _ in 0..64 {
        match &current {
            FireCell::Reference(ptr) => match ctx.get_value(*ptr) {
                Some(FireValue::Cell(inner)) => current = inner.clone(),
                _ => return current,
            },

            _ => return current,
        }
    }

    current
}

/// The Fire name of a value's kind, for error messages.
pub fn kind_name(ctx: &FireNativeFunctionCallContext, cell: &FireCell) -> &'static str {
    match deref_cell(ctx, cell) {
        FireCell::Nil => "nil",
        FireCell::Int(_) => "int",
        FireCell::Uint(_) => "uint",
        FireCell::Float32(_) => "f32",
        FireCell::Float64(_) => "f64",
        FireCell::Byte(_) => "byte",
        FireCell::Bool(_) => "bool",

        FireCell::Reference(ptr) => match ctx.get_value(ptr) {
            Some(FireValue::Box(FireBox::String(_))) => "string",
            Some(FireValue::Box(FireBox::Vector(_))) => "vec",
            Some(FireValue::Box(FireBox::Map(_))) => "map",
            Some(FireValue::Box(FireBox::Object(_))) => "object",
            Some(FireValue::Box(FireBox::Type(_))) => "type",
            Some(FireValue::Box(FireBox::Module(_))) => "module",
            Some(FireValue::Box(FireBox::Function(_))) => "function",
            Some(FireValue::Box(FireBox::Operation(_))) => "operation",
            Some(FireValue::Box(FireBox::Thread(_))) => "thread",
            Some(FireValue::Cell(_)) => "reference",
            None => "missing value",
        },
    }
}

/// `<name>() expected <expected> as argument N, got <kind>`.
pub fn arg_error(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
    expected: &str,
) -> FireError {
    let got = arg(ctx, index);

    fail(format!(
        "{name}() expected {expected} as argument {}, got {}",
        index + 1,
        kind_name(ctx, &got)
    ))
}

/// The string a cell references, or an error if it is not a string.
pub fn cell_to_string(
    ctx: &FireNativeFunctionCallContext,
    cell: &FireBindedCell,
) -> Result<String, FireError> {
    match string_of(ctx, cell.value()) {
        Some(value) => Ok(value),
        None => Err(fail("expected string value")),
    }
}

/// The string `cell` references, if it references one.
pub fn string_of(ctx: &FireNativeFunctionCallContext, cell: &FireCell) -> Option<String> {
    match deref_cell(ctx, cell) {
        FireCell::Reference(ptr) => match ctx.get_value(ptr) {
            Some(FireValue::Box(FireBox::String(value))) => Some(value.clone()),
            _ => None,
        },

        _ => None,
    }
}

pub fn arg_string(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<String, FireError> {
    match string_of(ctx, &arg(ctx, index)) {
        Some(value) => Ok(value),
        None => Err(arg_error(ctx, name, index, "a string")),
    }
}

/// A string, or `None` for `nil`.
pub fn arg_optional_string(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<Option<String>, FireError> {
    match arg(ctx, index) {
        FireCell::Nil => Ok(None),

        cell => match string_of(ctx, &cell) {
            Some(value) => Ok(Some(value)),
            None => Err(arg_error(ctx, name, index, "a string or nil")),
        },
    }
}

pub fn arg_int(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<isize, FireError> {
    match arg(ctx, index) {
        FireCell::Int(value) => Ok(value),
        _ => Err(arg_error(ctx, name, index, "an int")),
    }
}

/// An `int` that is not negative, as a `usize`.
pub fn arg_non_negative_int(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<usize, FireError> {
    match arg(ctx, index) {
        FireCell::Int(value) if value >= 0 => Ok(value as usize),

        FireCell::Int(value) => Err(fail(format!(
            "{name}() expected a non-negative int as argument {}, got {value}",
            index + 1
        ))),

        _ => Err(arg_error(ctx, name, index, "an int")),
    }
}

pub fn arg_uint(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<usize, FireError> {
    match arg(ctx, index) {
        FireCell::Uint(value) => Ok(value),
        _ => Err(arg_error(ctx, name, index, "a uint")),
    }
}

pub fn arg_bool(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<bool, FireError> {
    match arg(ctx, index) {
        FireCell::Bool(value) => Ok(value),
        _ => Err(arg_error(ctx, name, index, "a bool")),
    }
}

pub fn arg_byte(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<u8, FireError> {
    match arg(ctx, index) {
        FireCell::Byte(value) => Ok(value),
        _ => Err(arg_error(ctx, name, index, "a byte")),
    }
}

/// A float argument, keeping its width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AxolFloat {
    F32(f32),
    F64(f64),
}

impl AxolFloat {
    pub fn kind(self) -> &'static str {
        match self {
            Self::F32(_) => "f32",
            Self::F64(_) => "f64",
        }
    }
}

/// An `f32` or an `f64`. Any other value is an error; for an integer the
/// error suggests converting it with `as f64`.
pub fn arg_float(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<AxolFloat, FireError> {
    match arg(ctx, index) {
        FireCell::Float32(value) => Ok(AxolFloat::F32(value)),
        FireCell::Float64(value) => Ok(AxolFloat::F64(value)),

        FireCell::Int(_) | FireCell::Uint(_) | FireCell::Byte(_) => {
            let got = arg(ctx, index);

            Err(fail(format!(
                "{name}() expected f32 or f64 as argument {}, got {}: use 'x as f64'",
                index + 1,
                kind_name(ctx, &got)
            )))
        }

        _ => Err(arg_error(ctx, name, index, "f32 or f64")),
    }
}

/// The items of the vector in argument `index`.
pub fn arg_vec(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<Vec<FireBindedCell>, FireError> {
    match arg(ctx, index) {
        FireCell::Reference(ptr) => match ctx.get_value(ptr) {
            Some(FireValue::Box(FireBox::Vector(vector))) => Ok(vector.values.clone()),
            _ => Err(arg_error(ctx, name, index, "a vec")),
        },

        _ => Err(arg_error(ctx, name, index, "a vec")),
    }
}

/// A vector whose items are all `byte`.
pub fn arg_bytes(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<Vec<u8>, FireError> {
    let items = match arg_vec(ctx, name, index) {
        Ok(items) => items,
        Err(_) => return Err(arg_error(ctx, name, index, "a vec of byte")),
    };

    let mut bytes = Vec::with_capacity(items.len());

    for (item_index, item) in items.iter().enumerate() {
        match deref_cell(ctx, item.value()) {
            FireCell::Byte(value) => bytes.push(value),

            other => {
                return Err(fail(format!(
                    "{name}() expected a vec of byte as argument {}, but item {item_index} is {}",
                    index + 1,
                    kind_name(ctx, &other)
                )));
            }
        }
    }

    Ok(bytes)
}

/// A vector whose items are all `string`.
pub fn arg_string_vec(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<Vec<String>, FireError> {
    let items = match arg_vec(ctx, name, index) {
        Ok(items) => items,
        Err(_) => return Err(arg_error(ctx, name, index, "a vec of string")),
    };

    let mut strings = Vec::with_capacity(items.len());

    for (item_index, item) in items.iter().enumerate() {
        match string_of(ctx, item.value()) {
            Some(value) => strings.push(value),

            None => {
                return Err(fail(format!(
                    "{name}() expected a vec of string as argument {}, but item {item_index} is {}",
                    index + 1,
                    kind_name(ctx, item.value())
                )));
            }
        }
    }

    Ok(strings)
}

/// Options passed as a map with string keys (`{"cwd" = "/tmp"}`).
pub struct AxolOptions {
    name: String,
    entries: HashMap<String, FireCell>,
}

/// The options map in argument `index`: missing or `nil` gives no options.
/// A key that is not a string, or not in `allowed_keys`, is an error, so a
/// misspelled option never goes unnoticed.
pub fn arg_map_options(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
    allowed_keys: &[&str],
) -> Result<AxolOptions, FireError> {
    let mut entries = HashMap::new();

    let map = match arg(ctx, index) {
        FireCell::Nil => {
            return Ok(AxolOptions {
                name: name.to_string(),
                entries,
            });
        }

        FireCell::Reference(ptr) => match ctx.get_value(ptr) {
            Some(FireValue::Box(FireBox::Map(map))) => map.clone(),
            _ => return Err(arg_error(ctx, name, index, "an options map")),
        },

        _ => return Err(arg_error(ctx, name, index, "an options map")),
    };

    for (key, value) in map.entries() {
        let key = match key {
            FireMapKey::String(key) => key.clone(),

            other => {
                return Err(fail(format!(
                    "{name}() options keys must be strings, got {}",
                    other.describe()
                )));
            }
        };

        if !allowed_keys.contains(&key.as_str()) {
            return Err(fail(format!(
                "{name}() got an unknown option {key:?} (valid options: {})",
                allowed_keys
                    .iter()
                    .map(|key| format!("{key:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }

        entries.insert(key, deref_cell(ctx, value.value()));
    }

    Ok(AxolOptions {
        name: name.to_string(),
        entries,
    })
}

impl AxolOptions {
    fn option_error(
        &self,
        ctx: &FireNativeFunctionCallContext,
        key: &str,
        cell: &FireCell,
        expected: &str,
    ) -> FireError {
        fail(format!(
            "{}() expected option {key:?} to be {expected}, got {}",
            self.name,
            kind_name(ctx, cell)
        ))
    }

    pub fn has(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    /// The raw cell of an option (references to cells followed).
    pub fn cell(&self, key: &str) -> Option<&FireCell> {
        self.entries.get(key)
    }

    pub fn string(
        &self,
        ctx: &FireNativeFunctionCallContext,
        key: &str,
    ) -> Result<Option<String>, FireError> {
        match self.entries.get(key) {
            None | Some(FireCell::Nil) => Ok(None),

            Some(cell) => match string_of(ctx, cell) {
                Some(value) => Ok(Some(value)),
                None => Err(self.option_error(ctx, key, cell, "a string")),
            },
        }
    }

    pub fn bool(
        &self,
        ctx: &FireNativeFunctionCallContext,
        key: &str,
    ) -> Result<Option<bool>, FireError> {
        match self.entries.get(key) {
            None | Some(FireCell::Nil) => Ok(None),
            Some(FireCell::Bool(value)) => Ok(Some(*value)),
            Some(cell) => Err(self.option_error(ctx, key, cell, "a bool")),
        }
    }

    /// A map from string to string, in insertion order.
    pub fn string_map(
        &self,
        ctx: &FireNativeFunctionCallContext,
        key: &str,
    ) -> Result<Option<Vec<(String, String)>>, FireError> {
        let cell = match self.entries.get(key) {
            None | Some(FireCell::Nil) => return Ok(None),
            Some(cell) => cell,
        };

        let map = match cell {
            FireCell::Reference(ptr) => match ctx.get_value(*ptr) {
                Some(FireValue::Box(FireBox::Map(map))) => map.clone(),
                _ => return Err(self.option_error(ctx, key, cell, "a map of string to string")),
            },

            _ => return Err(self.option_error(ctx, key, cell, "a map of string to string")),
        };

        let mut pairs = Vec::with_capacity(map.len());

        for (map_key, value) in map.entries() {
            let map_key = match map_key {
                FireMapKey::String(map_key) => map_key.clone(),
                _ => return Err(self.option_error(ctx, key, cell, "a map of string to string")),
            };

            match string_of(ctx, value.value()) {
                Some(value) => pairs.push((map_key, value)),
                None => return Err(self.option_error(ctx, key, cell, "a map of string to string")),
            }
        }

        Ok(Some(pairs))
    }
}

// ======================
// Building values
// ======================

pub fn nil() -> Result<FireBindedCell, FireError> {
    Ok(nil_cell())
}

pub fn nil_cell() -> FireBindedCell {
    FireBinded::Mutable(FireCell::Nil)
}

pub fn int_cell(value: isize) -> FireBindedCell {
    FireBinded::Mutable(FireCell::Int(value))
}

pub fn uint_cell(value: usize) -> FireBindedCell {
    FireBinded::Mutable(FireCell::Uint(value))
}

pub fn bool_cell(value: bool) -> FireBindedCell {
    FireBinded::Mutable(FireCell::Bool(value))
}

pub fn f32_cell(value: f32) -> FireBindedCell {
    FireBinded::Mutable(FireCell::Float32(value))
}

pub fn f64_cell(value: f64) -> FireBindedCell {
    FireBinded::Mutable(FireCell::Float64(value))
}

pub fn byte_cell(value: u8) -> FireBindedCell {
    FireBinded::Mutable(FireCell::Byte(value))
}

pub fn float_cell(value: AxolFloat) -> FireBindedCell {
    match value {
        AxolFloat::F32(value) => f32_cell(value),
        AxolFloat::F64(value) => f64_cell(value),
    }
}

/// An `int` from a count or size that does not fit it is clamped; no size
/// the std deals with comes close.
pub fn usize_to_int(value: usize) -> isize {
    isize::try_from(value).unwrap_or(isize::MAX)
}

pub fn string_cell(ctx: &mut FireNativeFunctionCallContext, value: String) -> FireBindedCell {
    let ptr = ctx.create_box(FireBox::String(value));

    FireBinded::Mutable(FireCell::Reference(ptr))
}

/// A string, or `nil` for `None`.
pub fn optional_string_cell(
    ctx: &mut FireNativeFunctionCallContext,
    value: Option<String>,
) -> FireBindedCell {
    match value {
        Some(value) => string_cell(ctx, value),
        None => nil_cell(),
    }
}

pub fn vec_cell(
    ctx: &mut FireNativeFunctionCallContext,
    values: Vec<FireBindedCell>,
) -> FireBindedCell {
    let ptr = ctx.create_box(FireBox::Vector(FireVector::new(values)));

    FireBinded::Mutable(FireCell::Reference(ptr))
}

pub fn bytes_cell(ctx: &mut FireNativeFunctionCallContext, bytes: &[u8]) -> FireBindedCell {
    let values = bytes.iter().map(|byte| byte_cell(*byte)).collect();

    vec_cell(ctx, values)
}

pub fn string_vec_cell(
    ctx: &mut FireNativeFunctionCallContext,
    strings: Vec<String>,
) -> FireBindedCell {
    let values = strings
        .into_iter()
        .map(|value| string_cell(ctx, value))
        .collect();

    vec_cell(ctx, values)
}

pub fn map_cell(
    ctx: &mut FireNativeFunctionCallContext,
    entries: Vec<(FireMapKey, FireBindedCell)>,
) -> FireBindedCell {
    let mut map = FireMap::new_empty();

    for (key, value) in entries {
        map.insert(key, value);
    }

    let ptr = ctx.create_box(FireBox::Map(map));

    FireBinded::Mutable(FireCell::Reference(ptr))
}

// ======================
// Exported types and typed objects
// ======================

/// Field naming an object's nominal type (see `operations`).
pub const TYPE_FIELD: &str = "__type";

/// Field holding a handle's id in its registry.
pub const ID_FIELD: &str = "__id";

/// Creates a custom type with `fields` (all `nil` by default) and a
/// `__type` field holding the type itself, and registers it as the immutable
/// global `name` of `module`. Methods are added afterwards with `add_method`,
/// so they can capture the pointers of the module's types.
///
/// The type is pinned: a std unit's globals are not reachable from the
/// program until it is imported, and the native functions of the module
/// keep the pointer.
pub fn new_type(
    fire: &mut FireEnv,
    module: &mut FireUnit,
    name: &str,
    fields: &[&str],
) -> FireHeapPtr {
    let type_ptr = fire.create_heap_value(FireValue::Box(FireBox::Type(FireType::Custom(
        FireCustomType {
            fields: HashMap::new(),
        },
    ))));

    let mut type_fields = HashMap::new();

    for field in fields {
        let field_ptr = fire.ensure_pooled_name_ptr(field.to_string());
        type_fields.insert(field_ptr, FireBinded::Mutable(FireCell::Nil));
    }

    let type_field_ptr = fire.ensure_pooled_name_ptr(TYPE_FIELD.to_string());
    type_fields.insert(
        type_field_ptr,
        FireBinded::Immutable(FireCell::Reference(type_ptr)),
    );

    if let Ok(FireValue::Box(FireBox::Type(FireType::Custom(custom)))) = fire.modify_heap(type_ptr)
    {
        custom.fields = type_fields;
    }

    fire.pinned_mut().insert(type_ptr);

    let name_ptr = fire.ensure_pooled_name_ptr(name.to_string());
    module.insert_global(name_ptr, FireBinded::Immutable(type_ptr));

    type_ptr
}

/// Adds the native method `name` to the type at `type_ptr`. A method gets
/// the object it is called on as argument 0 (`f.read_line()` is
/// `read_line(f)`).
pub fn add_method<F>(fire: &mut FireEnv, type_ptr: FireHeapPtr, name: &str, method: F)
where
    F: Fn(&mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> + 'static,
{
    let name_ptr = fire.ensure_pooled_name_ptr(name.to_string());
    let method_ptr = fire.create_heap_value(FireValue::Box(FireBox::Function(
        FireFunction::new_native(method),
    )));

    if let Ok(FireValue::Box(FireBox::Type(FireType::Custom(custom)))) = fire.modify_heap(type_ptr)
    {
        custom.fields.insert(
            name_ptr,
            FireBinded::Immutable(FireCell::Reference(method_ptr)),
        );
    }
}

/// An object of the type at `type_ptr`, built like `T:{...}` in Fire: the
/// type's fields (its `__type` and methods included) with `fields` set on
/// top.
pub fn new_typed_object(
    ctx: &mut FireNativeFunctionCallContext,
    type_ptr: FireHeapPtr,
    fields: Vec<(&str, FireBindedCell)>,
) -> Result<FireBindedCell, FireError> {
    let fields = fields
        .into_iter()
        .map(|(name, value)| {
            let name_ptr = ctx.env_mut().ensure_pooled_name_ptr(name.to_string());

            (name_ptr, value)
        })
        .collect();

    new_object_of(ctx, type_ptr, fields)
}

/// `new_typed_object` with names that are already pooled, for what makes many
/// objects of a type: finding a name is slow.
pub fn new_object_of(
    ctx: &mut FireNativeFunctionCallContext,
    type_ptr: FireHeapPtr,
    fields: Vec<(FireNamePoolPtr, FireBindedCell)>,
) -> Result<FireBindedCell, FireError> {
    let mut object_fields = match ctx.get_value(type_ptr) {
        Some(FireValue::Box(FireBox::Type(FireType::Custom(custom)))) => custom.fields.clone(),
        Some(_) => return Err(FireError::ExpectedObject),
        None => return Err(FireError::HeapValueNotFound(type_ptr)),
    };

    object_fields.extend(fields);

    let ptr = ctx.create_box(FireBox::Object(FireObject::new(object_fields)));

    Ok(FireBinded::Mutable(FireCell::Reference(ptr)))
}

/// A handle object of the type at `type_ptr` for the resource `id`.
pub fn new_handle_object(
    ctx: &mut FireNativeFunctionCallContext,
    type_ptr: FireHeapPtr,
    id: u64,
    fields: Vec<(&str, FireBindedCell)>,
) -> Result<FireBindedCell, FireError> {
    let mut all_fields = vec![(ID_FIELD, FireBinded::Immutable(FireCell::Int(id as isize)))];
    all_fields.extend(fields);

    new_typed_object(ctx, type_ptr, all_fields)
}

/// The field `name` of the object `cell` references, if any.
pub fn object_field(
    ctx: &mut FireNativeFunctionCallContext,
    cell: &FireCell,
    name: &str,
) -> Option<FireCell> {
    let name_ptr = ctx.env_mut().ensure_pooled_name_ptr(name.to_string());

    match deref_cell(ctx, cell) {
        FireCell::Reference(ptr) => match ctx.get_value(ptr) {
            Some(FireValue::Box(FireBox::Object(object))) => object
                .fields
                .get(&name_ptr)
                .map(|value| deref_cell(ctx, value.value())),
            _ => None,
        },

        _ => None,
    }
}

/// The handle id of the object a method was called on (argument 0). The
/// object's `__type` must be the type at `type_ptr`: `name` is the method
/// (`fs:File.read_line`) and `kind` what the handle is (`fs:File`).
pub fn receiver_handle_id(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    kind: &str,
    type_ptr: FireHeapPtr,
) -> Result<u64, FireError> {
    let receiver = arg(ctx, 0);
    let wrong_receiver = || fail(format!("{name}() must be called on a {kind}"));

    match object_field(ctx, &receiver, TYPE_FIELD) {
        Some(FireCell::Reference(ptr)) if ptr == type_ptr => {}
        _ => return Err(wrong_receiver()),
    }

    match object_field(ctx, &receiver, ID_FIELD) {
        Some(FireCell::Int(id)) if id >= 0 => Ok(id as u64),
        _ => Err(wrong_receiver()),
    }
}

// ======================
// Handles
// ======================

/// A registry of open resources (files, sockets, ...) by id. A module keeps
/// one in a `thread_local!`; the Fire object only holds the id.
///
/// An entry is `None` once closed, so using a closed handle is an error
/// that says so, and closing twice does nothing.
pub struct AxolHandles<T> {
    /// What a handle is, for errors: `"file"`, `"socket"`.
    kind: &'static str,
    next_id: Cell<u64>,
    entries: RefCell<HashMap<u64, Option<T>>>,
}

impl<T> AxolHandles<T> {
    pub fn new(kind: &'static str) -> Self {
        Self {
            kind,
            next_id: Cell::new(1),
            entries: RefCell::new(HashMap::new()),
        }
    }

    /// Stores `value` and returns its new id.
    pub fn insert(&self, value: T) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);

        self.entries.borrow_mut().insert(id, Some(value));

        id
    }

    fn closed_error(&self, name: &str) -> FireError {
        fail(format!("{name}() called on a closed {}", self.kind))
    }

    fn unknown_error(&self, name: &str) -> FireError {
        fail(format!("{name}() called on an unknown {}", self.kind))
    }

    /// Runs `f` on the open resource `id`. `f` must not run Fire code.
    pub fn with<R>(
        &self,
        id: u64,
        name: &str,
        f: impl FnOnce(&mut T) -> Result<R, FireError>,
    ) -> Result<R, FireError> {
        let mut entries = self.entries.borrow_mut();

        match entries.get_mut(&id) {
            Some(Some(value)) => f(value),
            Some(None) => Err(self.closed_error(name)),
            None => Err(self.unknown_error(name)),
        }
    }

    /// Takes the open resource `id` out of the registry: the handle counts
    /// as closed afterwards.
    pub fn take(&self, id: u64, name: &str) -> Result<T, FireError> {
        let mut entries = self.entries.borrow_mut();

        match entries.get_mut(&id) {
            Some(slot @ Some(_)) => match slot.take() {
                Some(value) => Ok(value),
                None => Err(self.closed_error(name)),
            },
            Some(None) => Err(self.closed_error(name)),
            None => Err(self.unknown_error(name)),
        }
    }

    /// Closes `id`: returns the resource if it was open (dropping it
    /// releases it). Closing a closed or unknown handle does nothing.
    pub fn close(&self, id: u64) -> Option<T> {
        match self.entries.borrow_mut().get_mut(&id) {
            Some(slot) => slot.take(),
            None => None,
        }
    }

    /// Closes everything, once no program will use it.
    pub fn close_all(&self) {
        drop(self.entries.take());
    }

    /// Empties the registry without closing what is open.
    pub fn forget_all(&self) {
        for value in self.entries.take().into_values().flatten() {
            std::mem::forget(value);
        }
    }

    pub fn is_open(&self, id: u64) -> bool {
        matches!(self.entries.borrow().get(&id), Some(Some(_)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_insert_with_close() {
        let handles = AxolHandles::new("thing");
        let id = handles.insert(5);

        assert_eq!(handles.with(id, "t", |v| Ok(*v + 1)).unwrap(), 6);
        assert_eq!(handles.close(id), Some(5));
        assert_eq!(handles.close(id), None);

        let err = handles.with(id, "m:T.f", |v| Ok(*v)).unwrap_err();
        assert!(format!("{err:?}").contains("m:T.f() called on a closed thing"));
    }

    #[test]
    fn handles_forget_or_close_all() {
        let value = std::rc::Rc::new(());
        let handles = AxolHandles::new("thing");

        let id = handles.insert(value.clone());
        handles.close_all();
        assert!(!handles.is_open(id));
        assert_eq!(std::rc::Rc::strong_count(&value), 1);

        let id = handles.insert(value.clone());
        handles.forget_all();
        assert!(!handles.is_open(id));
        assert_eq!(std::rc::Rc::strong_count(&value), 2);
    }

    #[test]
    fn handles_take() {
        let handles = AxolHandles::new("thing");
        let id = handles.insert("a");

        assert_eq!(handles.take(id, "t").unwrap(), "a");
        assert!(handles.take(id, "t").is_err());
        assert!(!handles.is_open(id));
    }
}
