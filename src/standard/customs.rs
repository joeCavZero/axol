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
//! - Operators on an object run a method of its type: `a + b` runs
//!   `a.__add(b)`. Only the left operand is asked, and the right one can be
//!   any value. Fire calls the method itself, like any function.
//! - `==` runs `__equal`, which must return a bool, and `!=` is always its
//!   opposite. Without it, objects are compared by identity.
//! - Built-in values get methods (`v.push(1)`, `t.join()`): see `methods`.

use fire::prelude::*;

use crate::standard::methods;
use crate::standard::utils::*;

/// Name of the constructor method `T(...)` calls.
const CONSTRUCTOR: &str = "__new";

/// Name of the method `==` and `!=` call.
const EQUAL: &str = "__equal";

pub fn register_customs(fire: &mut FireEnv, unit: &mut FireUnit) -> Result<(), FireError> {
    // One shared native function runs every constructor (see `construct`).
    let construct_ptr = pinned_function(fire, construct);

    match unit.register_custom_call(move |ctx| call(ctx, construct_ptr)) {
        Ok(()) => {}

        Err(e) => {
            return Err(e);
        }
    }

    match register_operators(fire, unit) {
        Ok(()) => {}

        Err(e) => {
            return Err(e);
        }
    }

    methods::register(fire, unit)
}

/// A native function that hooks return. Nothing in the program references
/// it, so it is pinned to keep the collector away from it.
fn pinned_function<F>(fire: &mut FireEnv, function: F) -> FireHeapPtr
where
    F: Fn(&mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> + 'static,
{
    let ptr = fire.create_heap_value(FireValue::Box(FireBox::Function(FireFunction::new_native(
        function,
    ))));
    fire.pinned_mut().insert(ptr);

    ptr
}

// ======================
// Constructors
// ======================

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

    let unit = ctx.unit().clone();

    call_function(ctx, &unit, constructor, args)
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

// ======================
// Operators
// ======================

fn register_operators(fire: &mut FireEnv, unit: &mut FireUnit) -> Result<(), FireError> {
    let registered = [
        unit.register_custom_add(operator(fire, "+", "__add")),
        unit.register_custom_subtract(operator(fire, "-", "__subtract")),
        unit.register_custom_multiply(operator(fire, "*", "__multiply")),
        unit.register_custom_divide(operator(fire, "/", "__divide")),
        unit.register_custom_power(operator(fire, "**", "__power")),
        unit.register_custom_remainder(operator(fire, "%", "__remainder")),
        unit.register_custom_negate(operator(fire, "-", "__negate")),
        unit.register_custom_concat(operator(fire, "..", "__concat")),
        unit.register_custom_and(operator(fire, "&", "__and")),
        unit.register_custom_or(operator(fire, "|", "__or")),
        unit.register_custom_not(operator(fire, "!", "__not")),
        unit.register_custom_less_than(operator(fire, "<", "__less")),
        unit.register_custom_less_equals_than(operator(fire, "<=", "__less_equal")),
        unit.register_custom_greater_than(operator(fire, ">", "__greater")),
        unit.register_custom_greater_equals_than(operator(fire, ">=", "__greater_equal")),
        unit.register_custom_equals(equality(fire, false)),
        unit.register_custom_not_equals(equality(fire, true)),
    ];

    for result in registered {
        match result {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    Ok(())
}

/// The hook of an operator, unary or binary: the left operand's `method`,
/// which Fire then calls with the operands.
fn operator(
    fire: &mut FireEnv,
    symbol: &'static str,
    method: &'static str,
) -> impl Fn(&mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> + 'static {
    let name = fire.ensure_pooled_name_ptr(method.to_string());

    move |ctx| match find_method(ctx, name, method) {
        Ok(Some(function)) => Ok(function),
        Ok(None) => Err(unsupported(ctx, symbol, method)),
        Err(e) => Err(e),
    }
}

/// The hook of `==`, or of `!=` with `invert`: a function that runs the left
/// operand's `__equal`, or nil without one, for Fire to compare identity.
fn equality(
    fire: &mut FireEnv,
    invert: bool,
) -> impl Fn(&mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> + 'static {
    let name = fire.ensure_pooled_name_ptr(EQUAL.to_string());
    let compare = pinned_function(fire, move |ctx| compare(ctx, name, invert));

    move |ctx| match find_method(ctx, name, EQUAL) {
        Ok(Some(_)) => Ok(FireBinded::Immutable(FireCell::Reference(compare))),
        Ok(None) => nil(),
        Err(e) => Err(e),
    }
}

/// `a.__equal(b)` for the operands `a` and `b`, inverted for `!=`.
fn compare(
    ctx: &mut FireNativeFunctionCallContext,
    name: FireNamePoolPtr,
    invert: bool,
) -> Result<FireBindedCell, FireError> {
    let method = match find_method(ctx, name, EQUAL) {
        Ok(Some(method)) => method,
        Ok(None) => return Err(FireError::ExpectedFunction),
        Err(e) => return Err(e),
    };

    let operands = vec![
        FireBinded::Mutable(arg(ctx, 0)),
        FireBinded::Mutable(arg(ctx, 1)),
    ];
    let unit = ctx.unit().clone();

    let result = match call_function(ctx, &unit, method, operands) {
        Ok(result) => result,
        Err(e) => return Err(e),
    };

    match deref_cell(ctx, result.value()) {
        FireCell::Bool(equal) => Ok(bool_cell(equal != invert)),

        other => Err(fail(format!(
            "{EQUAL} must return a bool, got {}",
            kind_name(ctx, &other)
        ))),
    }
}

/// The function in the field `name` of the left operand (`arg 0`), if it is
/// an object that has one, its type's methods included.
fn find_method(
    ctx: &FireNativeFunctionCallContext,
    name: FireNamePoolPtr,
    method: &str,
) -> Result<Option<FireBindedCell>, FireError> {
    let object = match arg(ctx, 0) {
        FireCell::Reference(ptr) => match ctx.get_value(ptr) {
            Some(FireValue::Box(FireBox::Object(object))) => object,
            _ => return Ok(None),
        },

        _ => return Ok(None),
    };

    let function = match object.fields.get(&name) {
        Some(function) => deref_cell(ctx, function.value()),
        None => return Ok(None),
    };

    match &function {
        FireCell::Reference(ptr)
            if matches!(
                ctx.get_value(*ptr),
                Some(FireValue::Box(FireBox::Function(_)))
            ) =>
        {
            Ok(Some(FireBinded::Immutable(function)))
        }

        _ => Err(fail(format!("'{method}' must be a function"))),
    }
}

/// The error of an operator without a method. With no object involved, it is
/// the one Fire gives when there are no hooks, with its hints.
fn unsupported(ctx: &FireNativeFunctionCallContext, symbol: &str, method: &str) -> FireError {
    let left = operand_kind(ctx, 0);

    if ctx.args_len() == 1 {
        let hint = match (symbol, left) {
            (_, "object") => format!(": the type has no {method}"),
            ("!", "int" | "uint" | "byte" | "f32" | "f64") => "; '!' only negates bools, compare instead (e.g. 'x == 0'); there are no bitwise operators".to_string(),
            ("!", _) => "; '!' only negates bools".to_string(),
            (_, "uint" | "byte") => "; uint and byte have no negative values, convert first (e.g. '-(x as int)')".to_string(),
            _ => "; unary '-' only negates int, f32 and f64".to_string(),
        };

        return FireError::UnsupportedOperation(format!(
            "cannot apply unary '{symbol}' to {left}{hint}"
        ));
    }

    let right = operand_kind(ctx, 1);

    let hint = match symbol {
        _ if left == "object" || right == "object" => format!(": the left type has no {method}"),
        "+" if left == "string" || right == "string" => {
            "; concatenate strings with '..'".to_string()
        }
        ".." => "; '..' concatenates strings, convert other values with 'as string'".to_string(),
        "&" | "|" => {
            "; '&' and '|' only combine bools (there are no bitwise operators)".to_string()
        }
        _ => String::new(),
    };

    FireError::UnsupportedOperation(format!(
        "cannot apply '{symbol}' to {left} and {right}{hint}"
    ))
}

/// The kind of an operand, as Fire's own errors about operators name it.
fn operand_kind(ctx: &FireNativeFunctionCallContext, index: usize) -> &'static str {
    match kind_name(ctx, &arg(ctx, index)) {
        "vec" => "vector",
        kind => kind,
    }
}
