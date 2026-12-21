//! Behaviour the ecosystem adds to Fire values through the unit's hooks.
//!
//! - Calling a custom type, `T(args...)`, runs its constructor: the `__new`
//!   method, called with only the call's arguments (`T.__new(args...)`, no
//!   `self`). `__new` builds the object itself and returns it:
//!
//!   ```fire
//!   type Point {
//!       var x: int;
//!       var y: int;
//!
//!       func __new(x, y) { return Point:{x = x, y = y}; }
//!   }
//!   ```
//!
//!   A subtype inherits `__new` like any other field, and the inherited
//!   `__new` still builds the parent type: `type Point3 : Point { ... }`
//!   needs its own `__new` (returning `Point3:{...}`) for `Point3(...)` to
//!   build a `Point3`. `T:{...}` always works, with or without `__new`.
//! - Thread values get the methods of `thread::methods` (`t.join()`, ...).

use fire::prelude::*;

use crate::standard::thread;

/// Name of the constructor method `T(...)` calls.
const CONSTRUCTOR: &str = "__new";

pub fn register_customs(fire: &mut FireEnv, unit: &mut FireUnit) -> Result<(), FireError> {
    // One shared native function runs every constructor (see `construct`).
    // Nothing in the program references it, so it is pinned to keep the
    // collector away from it.
    let construct_ptr = fire.create_heap_value(FireValue::Box(FireBox::Function(
        FireFunction::new_native(construct),
    )));
    fire.pinned_mut().insert(construct_ptr);

    match unit.register_custom_call(move |ctx| call(ctx, construct_ptr)) {
        Ok(()) => {}

        Err(e) => {
            return Err(e);
        }
    }

    for (name, method) in thread::methods() {
        match unit.register_custom_access(fire, name, method) {
            Ok(()) => {}

            Err(e) => {
                return Err(e);
            }
        }
    }

    Ok(())
}

/// Resolves a call to a value that is not a function. Fire then runs the
/// returned function with the called value as its first argument, followed
/// by the call's arguments. Only custom types with a `__new` function are
/// callable: the call resolves to `construct`.
fn call(
    ctx: &mut FireNativeFunctionCallContext,
    construct_ptr: FireHeapPtr,
) -> Result<FireBindedCell, FireError> {
    match find_constructor(ctx) {
        Ok(_) => Ok(FireBinded::Immutable(FireCell::Reference(construct_ptr))),
        Err(e) => Err(e),
    }
}

/// Runs `T.__new(args...)` for a call `T(args...)`: it gets `T` first (from
/// the call hook) and passes on only the call's arguments, as an ordinary
/// Fire call (missing arguments are nil, variadics packed). The return value
/// of `__new` is not checked. An error inside `__new` comes back as an error
/// of this call, so a `try T(...)` catches it.
fn construct(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let constructor = match find_constructor(ctx) {
        Ok(constructor) => constructor,
        Err(e) => return Err(e),
    };

    let mut args = Vec::new();

    for index in 1..ctx.args_len() {
        match ctx.get_arg_cell(index) {
            Some(arg) => args.push(arg.clone()),
            None => break,
        }
    }

    let thread = ctx.thread();
    let unit = ctx.unit().clone();

    call_function_sync(ctx.env_mut(), thread, &unit, constructor, args)
}

/// The `__new` function of the custom type in `arg 0`.
fn find_constructor(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let constructor_name = ctx
        .env_mut()
        .ensure_pooled_name_ptr(CONSTRUCTOR.to_string());

    let called_ptr = match ctx.get_arg_cell(0).map(|cell| cell.value()) {
        Some(FireCell::Reference(ptr)) => *ptr,
        _ => return Err(not_callable()),
    };

    let constructor = match ctx.get_value(called_ptr) {
        Some(FireValue::Box(FireBox::Type(FireType::Custom(custom_type)))) => {
            match custom_type.fields.get(&constructor_name) {
                Some(constructor) => constructor.clone(),

                None => {
                    return Err(FireError::CannotCallValue(format!(
                        "type has no constructor: declare 'func {CONSTRUCTOR}(...)' or build it with T:{{...}}"
                    )));
                }
            }
        }

        Some(_) => return Err(not_callable()),

        None => return Err(FireError::HeapValueNotFound(called_ptr)),
    };

    let is_function = match constructor.value() {
        FireCell::Reference(ptr) => matches!(
            ctx.get_value(*ptr),
            Some(FireValue::Box(FireBox::Function(_)))
        ),

        _ => false,
    };

    if !is_function {
        return Err(FireError::CannotCallValue(format!(
            "'{CONSTRUCTOR}' must be a function"
        )));
    }

    Ok(constructor)
}

fn not_callable() -> FireError {
    FireError::CannotCallValue("value is not callable".to_string())
}
