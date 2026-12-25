//! The `threads` module and the methods of thread values.
//!
//! Threads are green threads run by Fire's scheduler on a single OS thread:
//! `spawn` only creates a thread and makes it active, and the scheduler
//! interleaves every active thread. When the program's `main` returns, the
//! threads still running are abandoned.
//!
//! Threads are independent: one that fails does not affect the others. Its
//! error is only seen by who asks for its result, with `join` or `get`.
//!
//! Module functions: `threads:spawn(f, args...)`, `threads:yield()`,
//! `threads:sleep(ms)`.
//!
//! Methods (registered by `methods::register`, `t` is the thread):
//! `t.pause()`, `t.resume()`, `t.cancel()`, `t.state()`, `t.is_finished()`,
//! `t.join()`, `t.get()` / `t.get(default)`.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use fire::prelude::*;

use crate::standard::utils::*;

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

/// The thread methods, by name, for `methods::register`.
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
// Threads of imported modules
// ======================

thread_local! {
    /// The threads started by the initializers that are running, one list for
    /// each module being imported, the innermost last.
    static MODULE_THREADS: RefCell<Vec<Vec<FireHeapPtr>>> = const { RefCell::new(Vec::new()) };
}

/// Runs `init`, the initializers of an imported module. Fire runs them apart
/// from the other threads, and forgets the threads they started when they end.
/// Here those go on, like the ones that the main file starts: a thread that
/// waits for a channel can't know that one of them is who sends to it.
pub fn run_module_init(
    fire: &mut FireEnv,
    init: FireHeapPtr,
    unit: &FireUnit,
) -> Result<FireBindedCell, FireError> {
    MODULE_THREADS.with_borrow_mut(|inits| inits.push(Vec::new()));

    let result = fire.run_isolated(init, unit);

    let mut threads = MODULE_THREADS
        .with_borrow_mut(|inits| inits.pop())
        .unwrap_or_default();

    let result = match result {
        Ok(result) => result,
        Err(e) => return Err(e),
    };

    threads.retain(|ptr| {
        matches!(
            fire.get_heap(*ptr),
            Some(FireValue::Box(FireBox::Thread(thread))) if !is_done(&thread.state)
        )
    });

    fire.active_threads_mut().extend(threads.iter().copied());

    // This module may be imported by the initializers of another one.
    MODULE_THREADS.with_borrow_mut(|inits| {
        if let Some(outer) = inits.last_mut() {
            outer.extend(threads);
        }
    });

    recheck_resources(fire);

    Ok(result)
}

/// Makes every thread that waits for something other than a thread, such as a
/// channel, look at it again. One that still has to wait just does so.
///
/// Waking one thread for each item sent is not enough when the one that woke
/// is paused or cancelled before it takes the item, or when an item was sent
/// while the thread that waits was not being scheduled.
fn recheck_resources(fire: &mut FireEnv) {
    let threads: Vec<FireHeapPtr> = fire.active_threads().iter().copied().collect();

    for ptr in threads {
        let target = match fire.get_heap(ptr) {
            Some(FireValue::Box(FireBox::Thread(thread))) => match thread.state {
                FireThreadState::Waiting(target) => target,
                _ => continue,
            },

            _ => continue,
        };

        if matches!(
            fire.get_heap(target),
            Some(FireValue::Box(FireBox::Thread(_)))
        ) {
            continue;
        }

        if let Ok(FireValue::Box(FireBox::Thread(thread))) = fire.modify_heap(ptr) {
            thread.state = FireThreadState::Running;
        }
    }
}

// ======================
// Module functions
// ======================

/// `threads:spawn(f, args...)`: runs `f(args...)` in a new thread and returns
/// the thread.
fn spawn(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_args_at_least(ctx, "threads:spawn", 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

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

    MODULE_THREADS.with_borrow_mut(|inits| {
        if let Some(threads) = inits.last_mut() {
            threads.push(thread_ptr);
        }
    });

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
    match expect_args(ctx, "threads:sleep", 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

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

        _ => {
            return Err(FireError::CannotCallValue(
                "threads:sleep() expected int milliseconds".into(),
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

/// `receiver` for a method that takes no arguments.
fn only_receiver(
    ctx: &FireNativeFunctionCallContext,
    method: &str,
) -> Result<FireHeapPtr, FireError> {
    match expect_method_args(ctx, method, 0) {
        Ok(()) => receiver(ctx, method),
        Err(e) => Err(e),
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
        Ok(FireValue::Box(FireBox::Thread(thread))) => Ok(thread),
        Ok(_) => Err(FireError::ExpectedThread),
        Err(FireError::HeapValueNotFound(_)) => Err(FireError::ThreadNotFound(ptr)),
        Err(e) => Err(e),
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
    let ptr = match only_receiver(ctx, "pause") {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    match thread_mut(ctx, ptr) {
        Ok(thread) => {
            if !is_done(&thread.state) {
                thread.state = FireThreadState::Paused;
            }

            recheck_resources(ctx.env_mut());

            nil()
        }

        Err(e) => Err(e),
    }
}

/// `t.resume()`: schedules a paused thread again. No effect otherwise.
fn resume(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let ptr = match only_receiver(ctx, "resume") {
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
    let ptr = match only_receiver(ctx, "cancel") {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    match thread_mut(ctx, ptr) {
        Ok(thread) => {
            if !is_done(&thread.state) {
                thread.state = FireThreadState::Cancelled;
            }

            recheck_resources(ctx.env_mut());

            nil()
        }

        Err(e) => Err(e),
    }
}

/// `t.state()`: `"running"`, `"finished"`, `"paused"`, `"waiting"`,
/// `"cancelled"`, `"failed"` or `"sleeping"`.
fn state(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let ptr = match only_receiver(ctx, "state") {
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
    let ptr = match only_receiver(ctx, "is_finished") {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    match thread_ref(ctx, ptr) {
        Ok(thread) => Ok(FireBinded::Mutable(FireCell::Bool(is_done(&thread.state)))),
        Err(e) => Err(e),
    }
}

/// `t.join()`: waits until the thread is done and returns its value, or
/// raises its error. A cancelled thread has no value: `nil`.
///
/// While the thread is not done, `wait_for_thread` makes Fire call `join`
/// again later, so nothing before it may have an effect that can't be
/// repeated.
fn join(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let ptr = match only_receiver(ctx, "join") {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    match thread_ref(ctx, ptr) {
        Ok(thread) => match &thread.result {
            FireThreadResult::Returned(value) => return Ok(value.clone()),
            FireThreadResult::Failed(e) => return Err(trim_positions((**e).clone())),
            FireThreadResult::Pending if is_done(&thread.state) => return nil(),
            FireThreadResult::Pending => {}
        },

        Err(e) => return Err(e),
    }

    let current = ctx.thread();

    if ptr == current {
        return Err(fail(
            "join() called by a thread on itself: it would wait forever",
        ));
    }

    match expect_can_wait(ctx, "join") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    schedule(ctx, ptr);

    match ctx.wait_for_thread(ptr) {
        // Ignored: `join` is called again.
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// Fails if the current thread can't wait, which is the case inside a function
/// that native code called. Fire refuses it too, but does not know what the
/// program called.
pub fn expect_can_wait(ctx: &FireNativeFunctionCallContext, name: &str) -> Result<(), FireError> {
    match thread_ref(ctx, ctx.thread()) {
        Ok(thread) if !thread.native_call_floors.is_empty() => Err(fail(format!(
            "{name}() can't wait inside a function called by a method, such as v.transform(f): no other thread runs until the method returns"
        ))),

        Ok(_) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Makes sure the scheduler runs a thread, and the ones it waits for. While
/// the initializers of an imported module run, Fire only schedules the
/// threads they start: joining one from outside would wait forever.
fn schedule(ctx: &mut FireNativeFunctionCallContext, ptr: FireHeapPtr) {
    let mut next = Some(ptr);

    while let Some(ptr) = next {
        if !ctx.env_mut().active_threads_mut().insert(ptr) {
            return;
        }

        next = match thread_ref(ctx, ptr).map(|thread| &thread.state) {
            Ok(FireThreadState::Waiting(target)) => Some(*target),
            _ => None,
        };
    }
}

/// `t.get()` / `t.get(default)`: the thread's return value, `default` (or
/// `nil`) while it has none, or its error if it failed.
fn get(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args_range(ctx, "get", 0, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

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
            FireThreadResult::Failed(e) => Err(trim_positions((**e).clone())),
        },

        Err(e) => Err(e),
    }
}
