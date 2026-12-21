//! The `threads` module and the methods of thread values.
//!
//! Threads are green threads run by Fire's scheduler on a single OS thread:
//! `spawn` only creates a thread and makes it active, and the scheduler
//! interleaves every active thread. When the program's `main` returns, the
//! threads still running are abandoned.
//!
//! Module functions: `threads:spawn(f, args...)`, `threads:yield()`,
//! `threads:sleep(ms)`.
//!
//! Methods (registered by `customs::register_customs`, `t` is the thread):
//! `t.pause()`, `t.resume()`, `t.cancel()`, `t.state()`, `t.is_finished()`,
//! `t.join()`, `t.get()` / `t.get(default)`.

use std::time::{Duration, Instant};

use fire::prelude::*;

use crate::standard::utils::*;

type AxolNativeFunction =
    fn(&mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError>;

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let functions: [(&str, AxolNativeFunction); 3] =
        [("spawn", spawn), ("yield", yield_now), ("sleep", sleep)];

    for (name, function) in functions {
        match module.register_immutable_native_function(fire, name, function) {
            Ok(()) => {}

            Err(e) => {
                return Err(e);
            }
        }
    }

    Ok(module)
}

/// The thread methods, by name, for `customs::register_customs`.
pub fn methods() -> [(&'static str, AxolNativeFunction); 7] {
    [
        ("pause", pause),
        ("resume", resume),
        ("cancel", cancel),
        ("state", state),
        ("is_finished", is_finished),
        ("join", join),
        ("get", get),
    ]
}

// ======================
// Module functions
// ======================

/// `threads:spawn(f, args...)`: runs `f(args...)` in a new thread and returns
/// the thread.
fn spawn(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let function_ptr = match ctx.get_arg_cell(0).map(|cell| cell.value()) {
        Some(FireCell::Reference(ptr)) => *ptr,

        _ => {
            return Err(FireError::CannotCallValue(
                "threads:spawn() expected a function".into(),
            ));
        }
    };

    match ctx.get_value(function_ptr) {
        // Fire and native functions can both be a thread's body.
        Some(FireValue::Box(FireBox::Function(_))) => {}

        _ => {
            return Err(FireError::CannotCallValue(
                "threads:spawn() expected a function".into(),
            ));
        }
    }

    let mut params = Vec::new();

    for index in 1..ctx.args_len() {
        match ctx.get_arg_cell(index) {
            Some(arg) => params.push(arg.clone()),
            None => break,
        }
    }

    // `create_thread` also makes the thread active.
    let thread_ptr = ctx
        .env_mut()
        .create_thread(function_ptr, 0, params, FireThreadState::Running);

    Ok(FireBinded::Mutable(FireCell::Reference(thread_ptr)))
}

/// `threads:yield()`: lets the other threads run.
fn yield_now(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "threads:yield") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match ctx.yield_now() {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `threads:sleep(ms)`: suspends the current thread for at least `ms`
/// milliseconds (a non-negative `int` or a `uint`).
fn sleep(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let millis = match ctx.get_arg_cell(0).map(|cell| cell.value()) {
        Some(FireCell::Int(value)) => {
            if *value < 0 {
                return Err(FireError::CannotCallValue(
                    "threads:sleep() expected non-negative milliseconds".into(),
                ));
            }

            *value as u64
        }

        Some(FireCell::Uint(value)) => *value as u64,

        Some(_) => {
            return Err(FireError::CannotCallValue(
                "threads:sleep() expected int milliseconds".into(),
            ));
        }

        None => {
            return Err(FireError::CannotCallValue(
                "threads:sleep() expected milliseconds".into(),
            ));
        }
    };

    let until = Instant::now() + Duration::from_millis(millis);

    match ctx.set_current_thread_state(FireThreadState::Sleeping(until)) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match ctx.yield_now() {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

// ======================
// Methods
// ======================

/// The thread the method was called on (`arg 0`).
///
/// It reads the pointer from the cell instead of asking for a mutable
/// argument, so the methods that change a thread's state also work on
/// `const t`: changing its state does not change a value of the program.
fn receiver(ctx: &FireNativeFunctionCallContext, method: &str) -> Result<FireHeapPtr, FireError> {
    let ptr = match ctx.get_arg_cell(0).map(|cell| cell.value()) {
        Some(FireCell::Reference(ptr)) => *ptr,

        _ => {
            return Err(FireError::CannotCallValue(format!(
                "{method}() expected a thread"
            )));
        }
    };

    match ctx.get_value(ptr) {
        Some(FireValue::Box(FireBox::Thread(_))) => Ok(ptr),

        Some(_) => Err(FireError::CannotCallValue(format!(
            "{method}() expected a thread"
        ))),

        None => Err(FireError::ThreadNotFound(ptr)),
    }
}

fn thread_ref<'a>(
    ctx: &'a FireNativeFunctionCallContext,
    ptr: FireHeapPtr,
) -> Result<&'a FireThread, FireError> {
    match ctx.get_value(ptr) {
        Some(FireValue::Box(FireBox::Thread(thread))) => Ok(thread),
        Some(_) => Err(FireError::ExpectedThread),
        None => Err(FireError::ThreadNotFound(ptr)),
    }
}

fn thread_mut<'a>(
    ctx: &'a mut FireNativeFunctionCallContext,
    ptr: FireHeapPtr,
) -> Result<&'a mut FireThread, FireError> {
    match ctx.get_value_mut(ptr) {
        Some(FireValue::Box(FireBox::Thread(thread))) => Ok(thread),
        Some(_) => Err(FireError::ExpectedThread),
        None => Err(FireError::ThreadNotFound(ptr)),
    }
}

/// Finished, failed or cancelled: the thread will not run again.
fn is_done(state: &FireThreadState) -> bool {
    matches!(
        state,
        FireThreadState::Finished | FireThreadState::Failed | FireThreadState::Cancelled
    )
}

/// `t.pause()`: stops scheduling the thread until `t.resume()`. No effect on
/// a thread that is done.
fn pause(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let ptr = match receiver(ctx, "pause") {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    match thread_mut(ctx, ptr) {
        Ok(thread) => {
            if !is_done(&thread.state) {
                thread.state = FireThreadState::Paused;
            }

            nil()
        }

        Err(e) => Err(e),
    }
}

/// `t.resume()`: schedules a paused thread again. No effect otherwise.
fn resume(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let ptr = match receiver(ctx, "resume") {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    match thread_mut(ctx, ptr) {
        Ok(thread) => {
            if matches!(thread.state, FireThreadState::Paused) {
                thread.state = FireThreadState::Running;
            }

            nil()
        }

        Err(e) => Err(e),
    }
}

/// `t.cancel()`: the thread never runs again. No effect on a thread that is
/// done.
fn cancel(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let ptr = match receiver(ctx, "cancel") {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    match thread_mut(ctx, ptr) {
        Ok(thread) => {
            if !is_done(&thread.state) {
                thread.state = FireThreadState::Cancelled;
            }

            nil()
        }

        Err(e) => Err(e),
    }
}

/// `t.state()`: `"running"`, `"finished"`, `"paused"`, `"waiting"`,
/// `"cancelled"`, `"failed"` or `"sleeping"`.
fn state(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let ptr = match receiver(ctx, "state") {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    let name = match thread_ref(ctx, ptr) {
        Ok(thread) => match thread.state {
            FireThreadState::Running => "running",
            FireThreadState::Finished => "finished",
            FireThreadState::Paused => "paused",
            FireThreadState::Waiting(_) => "waiting",
            FireThreadState::Cancelled => "cancelled",
            FireThreadState::Failed => "failed",
            FireThreadState::Sleeping(_) => "sleeping",
        },

        Err(e) => return Err(e),
    };

    Ok(string_cell(ctx, name.to_string()))
}

/// `t.is_finished()`: whether the thread is done (finished, failed or
/// cancelled), so a polling loop never waits forever on a failed thread.
fn is_finished(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let ptr = match receiver(ctx, "is_finished") {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    match thread_ref(ctx, ptr) {
        Ok(thread) => Ok(FireBinded::Mutable(FireCell::Bool(is_done(&thread.state)))),
        Err(e) => Err(e),
    }
}

/// `t.join()`: waits for the thread.
///
/// If the thread already has a result, `join` returns its value (or raises
/// its error). Otherwise the current thread waits until `t` is done and
/// `join` returns `nil`: read the value afterwards with `t.get()`.
fn join(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let ptr = match receiver(ctx, "join") {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    match thread_ref(ctx, ptr) {
        Ok(thread) => match &thread.result {
            FireThreadResult::Returned(value) => return Ok(value.clone()),
            FireThreadResult::Failed(e) => return Err((**e).clone()),

            FireThreadResult::Pending => {
                // A cancelled thread has no result and never gets one.
                if is_done(&thread.state) {
                    return nil();
                }
            }
        },

        Err(e) => return Err(e),
    }

    match ctx.set_current_thread_state(FireThreadState::Waiting(ptr)) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match ctx.yield_now() {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `t.get()` / `t.get(default)`: the thread's return value, `default` (or
/// `nil`) while it has none, or its error if it failed.
fn get(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let ptr = match receiver(ctx, "get") {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    let default = match ctx.get_arg_cell(1) {
        Some(cell) => cell.clone(),
        None => FireBinded::Mutable(FireCell::Nil),
    };

    match thread_ref(ctx, ptr) {
        Ok(thread) => match &thread.result {
            FireThreadResult::Returned(value) => Ok(value.clone()),
            FireThreadResult::Pending => Ok(default),
            FireThreadResult::Failed(e) => Err((**e).clone()),
        },

        Err(e) => Err(e),
    }
}
