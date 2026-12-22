//! What the methods that take a function (`v.transform(f)`) share: calling it, and
//! protecting the values they hold in the meantime.

use std::cell::Cell;

use fire::prelude::*;

use super::argument_error;
use crate::standard::utils::*;

/// How many method calls may be waiting for their functions at once (a
/// function that calls `v.filter(...)` inside another `filter`, and so on).
/// Each level uses the native stack, which would otherwise overflow and
/// abort the process; this gives an error instead. A debug build overflows
/// an 8 MiB stack after some 150 levels.
const MAX_DEPTH: usize = 100;

thread_local! {
    static DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// The function a method got, with the extra arguments of the method call:
/// they are passed on to every call, after the ones the method gives.
pub struct AxolCallback {
    /// The method, for errors.
    name: &'static str,
    function: FireBindedCell,
    extras: Vec<FireBindedCell>,
    unit: FireUnit,
}

impl AxolCallback {
    /// The function in argument `index`; the arguments after it are the
    /// extra ones. A custom type is accepted too: calling it runs `__new`.
    pub fn new(
        ctx: &FireNativeFunctionCallContext,
        name: &'static str,
        index: usize,
    ) -> Result<Self, FireError> {
        let function = arg(ctx, index);

        let callable = match &function {
            FireCell::Reference(ptr) => matches!(
                ctx.get_value(*ptr),
                Some(FireValue::Box(
                    FireBox::Function(_) | FireBox::Type(FireType::Custom(_))
                ))
            ),

            _ => false,
        };

        if !callable {
            return Err(argument_error(ctx, name, index, "a function"));
        }

        let extras = (index + 1..ctx.args_len())
            .map(|extra| FireBinded::Mutable(arg(ctx, extra)))
            .collect();

        Ok(Self {
            name,
            function: FireBinded::Mutable(function),
            extras,
            unit: ctx.unit().clone(),
        })
    }

    /// `f(args..., extras...)`. An error inside `f` is the method's error.
    pub fn call(
        &self,
        ctx: &mut FireNativeFunctionCallContext,
        mut args: Vec<FireBindedCell>,
    ) -> Result<FireBindedCell, FireError> {
        let depth = DEPTH.get();

        if depth >= MAX_DEPTH {
            return Err(fail(format!(
                "{}() is nested too deeply: more than {MAX_DEPTH} methods are waiting for their functions",
                self.name
            )));
        }

        args.extend(self.extras.iter().cloned());

        let thread = ctx.thread();

        DEPTH.set(depth + 1);

        let result = call_function_sync(
            ctx.env_mut(),
            thread,
            &self.unit,
            self.function.clone(),
            args,
        );

        DEPTH.set(depth);

        result
    }

    /// `call`, for a function that must return a bool.
    pub fn test(
        &self,
        ctx: &mut FireNativeFunctionCallContext,
        args: Vec<FireBindedCell>,
    ) -> Result<bool, FireError> {
        let result = match self.call(ctx, args) {
            Ok(result) => result,
            Err(e) => return Err(e),
        };

        match deref_cell(ctx, result.value()) {
            FireCell::Bool(result) => Ok(result),

            other => Err(fail(format!(
                "{}() expected its function to return a bool, got {}",
                self.name,
                kind_name(ctx, &other)
            ))),
        }
    }
}

/// Values a method holds while Fire code runs. The program may no longer
/// refer to them (the function can empty the vector it is called for), so
/// they are kept in a pinned vector of their own, which the garbage
/// collector never frees.
///
/// The receiver, the function and the extra arguments need no protection:
/// they stay on the thread's stack until the method returns.
pub struct AxolRoots {
    ptr: FireHeapPtr,
}

impl AxolRoots {
    /// Protects one more value.
    pub fn push(
        &self,
        ctx: &mut FireNativeFunctionCallContext,
        value: FireBindedCell,
    ) -> Result<(), FireError> {
        match ctx.get_value_mut(self.ptr) {
            Ok(FireValue::Box(FireBox::Vector(vector))) => {
                vector.push(value);
                Ok(())
            }

            Ok(_) => Err(FireError::ExpectedVector),
            Err(e) => Err(e),
        }
    }
}

/// Runs `body` with `items` protected from the garbage collector.
pub fn with_roots<R>(
    ctx: &mut FireNativeFunctionCallContext,
    items: &[FireBindedCell],
    body: impl FnOnce(&mut FireNativeFunctionCallContext, &AxolRoots) -> Result<R, FireError>,
) -> Result<R, FireError> {
    let ptr = ctx.create_box(FireBox::Vector(FireVector::new(items.to_vec())));
    ctx.env_mut().pinned_mut().insert(ptr);

    let result = body(ctx, &AxolRoots { ptr });

    ctx.env_mut().pinned_mut().remove(&ptr);

    result
}
